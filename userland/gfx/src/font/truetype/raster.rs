//! Unhinted, aliased TrueType rasterization using caller-owned scratch.

mod simple;

use self::simple::GlyphPoint;
use super::TrueTypeFont;
use crate::{Canvas, Color, Point, Rect};

const SUBPIXEL: i64 = 256;
const HALF: i64 = SUBPIXEL / 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RasterError {
    InvalidSize,
    InvalidGlyph,
    InvalidOutline,
    CompositeGlyph,
    ScratchTooSmall,
}

/// Working storage reused across glyphs. Subdivision and scan conversion
/// require no heap allocation. Large buffers can live outside the stack.
pub struct TrueTypeRasterizer<const POINTS: usize = 512, const EDGES: usize = 1024> {
    points: [GlyphPoint; POINTS],
    edges: [Edge; EDGES],
    crossings: [Crossing; EDGES],
}

impl<const POINTS: usize, const EDGES: usize> Default for TrueTypeRasterizer<POINTS, EDGES> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const POINTS: usize, const EDGES: usize> TrueTypeRasterizer<POINTS, EDGES> {
    pub const fn new() -> Self {
        Self {
            points: [GlyphPoint::ZERO; POINTS],
            edges: [Edge::ZERO; EDGES],
            crossings: [Crossing { x: 0, winding: 0 }; EDGES],
        }
    }

    /// Draws a glyph at the specified baseline and pixel size. Empty glyphs
    /// draw nothing. A rejected outline leaves the canvas untouched.
    pub fn draw(
        &mut self,
        canvas: &mut Canvas<'_>,
        font: TrueTypeFont<'_>,
        index: u16,
        baseline: Point,
        pixels_per_em: u16,
        color: Color,
    ) -> Result<(), RasterError> {
        if pixels_per_em == 0 {
            return Err(RasterError::InvalidSize);
        }
        let bytes = font.glyph_bytes(index).ok_or(RasterError::InvalidGlyph)?;
        if bytes.is_empty() {
            return Ok(());
        }
        let outline = font.outline(index).ok_or(RasterError::InvalidOutline)?;
        let contours =
            usize::try_from(outline.contour_count).map_err(|_| RasterError::CompositeGlyph)?;
        if contours == 0 {
            return Ok(());
        }
        let (ends, points) = simple::decode(outline.data, contours, &mut self.points)?;
        let scale = i64::from(pixels_per_em) * SUBPIXEL;
        let em = i64::from(font.units_per_em());
        let project = |point: GlyphPoint| Vertex {
            x: i64::from(baseline.x) * SUBPIXEL + i64::from(point.xy[0]) * scale / em,
            y: i64::from(baseline.y) * SUBPIXEL - i64::from(point.xy[1]) * scale / em,
        };

        let mut edges = Edges {
            storage: &mut self.edges,
            len: 0,
        };
        let mut begin = 0;
        for &end in ends {
            let end = usize::from(u16::from_be_bytes(end)) + 1;
            edges.contour(&points[begin..end], project)?;
            begin = end;
        }
        fill(
            canvas,
            &edges.storage[..edges.len],
            &mut self.crossings,
            color,
        );
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Vertex {
    x: i64,
    y: i64,
}

impl Vertex {
    fn midpoint(self, other: Self) -> Self {
        Self {
            x: (self.x + other.x).div_euclid(2),
            y: (self.y + other.y).div_euclid(2),
        }
    }
}

#[derive(Clone, Copy)]
struct Edge {
    top: Vertex,
    bottom: Vertex,
    winding: i32,
}

impl Edge {
    const ZERO: Self = Self {
        top: Vertex { x: 0, y: 0 },
        bottom: Vertex { x: 0, y: 0 },
        winding: 0,
    };
}

struct Edges<'a> {
    storage: &'a mut [Edge],
    len: usize,
}

impl Edges<'_> {
    fn line(&mut self, from: Vertex, to: Vertex) -> Result<(), RasterError> {
        let edge = if from.y < to.y {
            Edge {
                top: from,
                bottom: to,
                winding: 1,
            }
        } else if from.y > to.y {
            Edge {
                top: to,
                bottom: from,
                winding: -1,
            }
        } else {
            return Ok(());
        };
        *self
            .storage
            .get_mut(self.len)
            .ok_or(RasterError::ScratchTooSmall)? = edge;
        self.len += 1;
        Ok(())
    }

    fn curve(
        &mut self,
        from: Vertex,
        control: Vertex,
        to: Vertex,
        depth: u8,
    ) -> Result<(), RasterError> {
        let middle = from.midpoint(to);
        if depth == 8
            || (middle
                .x
                .abs_diff(control.x)
                .max(middle.y.abs_diff(control.y))
                <= 64)
        {
            return self.line(from, to);
        }
        let left = from.midpoint(control);
        let right = control.midpoint(to);
        let join = left.midpoint(right);
        self.curve(from, left, join, depth + 1)?;
        self.curve(join, right, to, depth + 1)
    }

    fn contour(
        &mut self,
        points: &[GlyphPoint],
        project: impl Fn(GlyphPoint) -> Vertex,
    ) -> Result<(), RasterError> {
        let (&first, tail) = points.split_first().ok_or(RasterError::InvalidOutline)?;
        let &last = points.last().ok_or(RasterError::InvalidOutline)?;
        let (start, remaining) = if first.on_curve() {
            (project(first), tail)
        } else if last.on_curve() {
            (project(last), &points[..points.len() - 1])
        } else {
            (project(last).midpoint(project(first)), points)
        };
        let mut current = start;
        let mut control: Option<Vertex> = None;
        for &point in remaining {
            let vertex = project(point);
            if point.on_curve() {
                if let Some(control) = control.take() {
                    self.curve(current, control, vertex, 0)?;
                } else {
                    self.line(current, vertex)?;
                }
                current = vertex;
            } else if let Some(previous) = control.replace(vertex) {
                let on_curve = previous.midpoint(vertex);
                self.curve(current, previous, on_curve, 0)?;
                current = on_curve;
            }
        }
        if let Some(control) = control {
            self.curve(current, control, start, 0)
        } else {
            self.line(current, start)
        }
    }
}

#[derive(Clone, Copy)]
struct Crossing {
    x: i64,
    winding: i32,
}

fn pixel_boundary(coordinate: i64) -> i64 {
    (coordinate + HALF - 1).div_euclid(SUBPIXEL)
}

fn fill(canvas: &mut Canvas<'_>, edges: &[Edge], crossings: &mut [Crossing], color: Color) {
    let Some(top) = edges.iter().map(|edge| edge.top.y).min() else {
        return;
    };
    let bottom = edges.iter().map(|edge| edge.bottom.y).max().unwrap_or(top);
    let height = i64::from(canvas.layout.height);
    let width = i64::from(canvas.layout.width);
    for row in pixel_boundary(top).clamp(0, height)..pixel_boundary(bottom).clamp(0, height) {
        let y = row * SUBPIXEL + HALF;
        let mut count = 0;
        for edge in edges {
            if edge.top.y <= y && y < edge.bottom.y {
                let dy = i128::from(y - edge.top.y);
                let dx = i128::from(edge.bottom.x - edge.top.x);
                let span = i128::from(edge.bottom.y - edge.top.y);
                let x = edge.top.x + (dy * dx).div_euclid(span) as i64;
                crossings[count] = Crossing {
                    x,
                    winding: edge.winding,
                };
                count += 1;
            }
        }
        let crossings = &mut crossings[..count];
        crossings.sort_unstable_by_key(|crossing| crossing.x);
        let mut winding = 0i64;
        let mut start = 0;
        for crossing in crossings {
            if winding == 0 {
                start = crossing.x;
            }
            winding += i64::from(crossing.winding);
            if winding == 0 {
                let left = pixel_boundary(start).clamp(0, width);
                let right = pixel_boundary(crossing.x).clamp(0, width);
                if right > left {
                    canvas.fill_rect(
                        Rect {
                            origin: Point {
                                x: left as i32,
                                y: row as i32,
                            },
                            width: (right - left) as u32,
                            height: 1,
                        },
                        color,
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
