//! QEMU-only AHCI transport test with a synthetic disk.

use crate::arch::x86_64::pci::{
    PciAddress,
    claim::{
        PciFunction, claim,
        dma::{DmaError, DmaReach, stats},
    },
};
use crate::mm::vmm::MmioRegion;
use kitty_ahci::{DMA_BYTES, QueueError, ReadQueue, first_ata_port, stop_all};

const POLLS: u32 = 10_000_000;

#[derive(Debug)]
enum Error {
    Claim,
    Bar,
    Dma,
    Queue(QueueError),
    Geometry,
    #[cfg(not(feature = "selftest-ahci-storage"))]
    Contents,
    #[cfg(not(feature = "selftest-ahci-storage"))]
    Bounds,
    Stop,
    Free,
    Retirement,
    #[cfg(feature = "selftest-ahci-storage")]
    Storage(&'static str),
}
impl From<QueueError> for Error {
    fn from(error: QueueError) -> Self {
        Self::Queue(error)
    }
}

enum Report {
    #[cfg(not(feature = "selftest-ahci-storage"))]
    Sectors,
    #[cfg(feature = "selftest-ahci-storage")]
    FileSystem(kitty_storage::gpt::HeaderCopy),
}

pub(super) fn check() {
    match run() {
        #[cfg(not(feature = "selftest-ahci-storage"))]
        Ok(Report::Sectors) => crate::console::debug_print(format_args!(
            "[ahci] sector reads verified: 12 sectors, slot reused, DMA freed after stop\n"
        )),
        #[cfg(feature = "selftest-ahci-storage")]
        Ok(Report::FileSystem(copy)) => crate::console::debug_print(format_args!(
            "[ahci] GPT/FAT32 read verified ({copy:?} GPT), DMA freed after stop\n"
        )),
        Err(Error::Queue(error)) => panic!("AHCI sector self-test failed: {error:?}"),
        #[cfg(feature = "selftest-ahci-storage")]
        Err(Error::Storage(error)) => panic!("AHCI storage self-test failed: {error}"),
        Err(error) => panic!("AHCI sector self-test failed: {error:?}"),
    }
}

fn run() -> Result<Report, Error> {
    let (mut function, abar, port) = discover_disk()?;
    stop_all(&abar, POLLS)?;
    let live_before = stats().0;
    let memory = function
        .alloc_dma(DMA_BYTES, DmaReach::Below4G)
        .map_err(|_| Error::Dma)?;
    let mut queue = match ReadQueue::new(memory, port) {
        Ok(queue) => queue,
        Err((memory, error)) => {
            function.free_dma(memory).map_err(|_| Error::Free)?;
            return Err(error.into());
        }
    };
    let tested = (|| {
        queue.configure(&abar)?;
        function.enable_bus_master().map_err(|_| Error::Dma)?;
        let geometry = queue.identify(&abar, POLLS)?;
        if geometry.sector_bytes() != 512 {
            return Err(Error::Geometry);
        }
        #[cfg(feature = "selftest-ahci-storage")]
        {
            let source = SectorSource {
                queue: core::cell::RefCell::new(&mut queue),
                registers: &abar,
                geometry,
            };
            let copy = super::storage_test::verify(source).map_err(Error::Storage)?;
            Ok(Report::FileSystem(copy))
        }
        #[cfg(not(feature = "selftest-ahci-storage"))]
        {
            if geometry.sector_count() != 4096 {
                return Err(Error::Geometry);
            }
            let mut out = [0xA5; 512];
            if queue.read_sector(&abar, 4096, &mut out, POLLS) != Err(QueueError::Bounds)
                || queue.read_sector(&abar, u64::MAX, &mut out, POLLS) != Err(QueueError::Bounds)
                || queue.read_sector(&abar, 0, &mut out[..511], POLLS) != Err(QueueError::Bounds)
                || out != [0xA5; 512]
            {
                return Err(Error::Bounds);
            }
            for _ in 0..2 {
                for sector in 0..12 {
                    queue.read_sector(&abar, sector, &mut out, POLLS)?;
                    if out
                        .iter()
                        .enumerate()
                        .any(|(index, byte)| *byte != ((sector * 17 + index as u64) % 251) as u8)
                    {
                        return Err(Error::Contents);
                    }
                }
            }
            queue.read_sector(&abar, 4095, &mut out, POLLS)?;
            if out != [0; 512] {
                return Err(Error::Contents);
            }
            #[cfg(not(feature = "selftest-ahci-storage"))]
            Ok(Report::Sectors)
        }
    })();
    // Always quiesce, including configuration/IDENTIFY/read failures.
    // Failed stop leaves the owned DmaBuffer leaked rather than reused.
    let stopped = stop_all(&abar, POLLS);
    let disabled = function.disable_bus_master();
    if stopped.is_err() || disabled.is_err() {
        return Err(Error::Stop);
    }
    function
        .free_dma(queue.into_dma())
        .map_err(|_| Error::Free)?;
    if stats().0 != live_before
        || function.bus_master_enabled() != Ok(false)
        || function.enable_bus_master() != Err(DmaError::Retired)
    {
        return Err(Error::Retirement);
    }
    tested
}

fn discover_disk() -> Result<(PciFunction, MmioRegion, u8), Error> {
    let mut result = Err(Error::Queue(QueueError::NoDisk));
    super::pci::walk(|address, header| {
        if result.is_ok()
            || !matches!(header.layout, kitty_pci::Layout::Endpoint(_))
            || (header.class, header.subclass, header.programming_interface) != (1, 6, 1)
        {
            return;
        }
        let candidate = probe(address);
        if !matches!(candidate, Err(Error::Queue(QueueError::NoDisk))) {
            result = candidate;
        }
    })
    .map_err(|_| Error::Claim)?;
    result
}

fn probe(address: kitty_pci::Address) -> Result<(PciFunction, MmioRegion, u8), Error> {
    let address =
        PciAddress::new(address.bus, address.device, address.function).map_err(|_| Error::Claim)?;
    let mut function = claim(address).map_err(|_| Error::Claim)?;
    let abar = function.map_bar(5).map_err(|_| Error::Bar)?;
    let port = first_ata_port(&abar)?.ok_or(QueueError::NoDisk)?;
    crate::console::debug_print(format_args!(
        "[ahci] selected SATA port {port} at {:02x}:{:02x}.{}\n",
        address.bus(),
        address.device(),
        address.function(),
    ));
    Ok((function, abar, port))
}

#[cfg(feature = "selftest-ahci-storage")]
struct SectorSource<'a, M, R> {
    queue: core::cell::RefCell<&'a mut ReadQueue<M>>,
    registers: &'a R,
    geometry: kitty_ahci::Identify,
}

#[cfg(feature = "selftest-ahci-storage")]
impl<M: kitty_hal::DmaMemory, R: kitty_hal::RegisterBlock> kitty_storage::ReadSectors
    for SectorSource<'_, M, R>
{
    fn sector_bytes(&self) -> u32 {
        self.geometry.sector_bytes()
    }
    fn sector_count(&self) -> u64 {
        self.geometry.sector_count()
    }
    fn read_sectors(&self, first: u64, out: &mut [u8]) -> Result<(), kitty_storage::ReadError> {
        let bytes = self.geometry.sector_bytes() as usize;
        if !out.len().is_multiple_of(bytes)
            || first
                .checked_add((out.len() / bytes) as u64)
                .is_none_or(|end| end > self.geometry.sector_count())
        {
            return Err(kitty_storage::ReadError);
        }
        let mut queue = self.queue.borrow_mut();
        for (index, sector) in out.chunks_exact_mut(bytes).enumerate() {
            queue
                .read_sector(self.registers, first + index as u64, sector, POLLS)
                .map_err(|_| kitty_storage::ReadError)?;
        }
        Ok(())
    }
}
