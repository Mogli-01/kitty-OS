//! QEMU-only admin queue test. The production shared-BAR contract is #194.

use crate::arch::x86_64::pci::{
    PciAddress,
    claim::{
        BarError, claim,
        dma::{DmaError, DmaReach, stats},
    },
};
use kitty_nvme::{ADMIN_DMA_BYTES, AdminQueue, Namespace, disable};

const POLLS: u32 = 1_000_000;

#[cfg(all(
    feature = "selftest-nvme-fat-write",
    not(feature = "selftest-nvme-storage")
))]
mod fat_write;

pub(super) fn check() {
    if let Err(error) = run() {
        panic!("NVMe admin self-test failed: {error}");
    }
}

fn run() -> Result<(), &'static str> {
    let mut found = None;
    super::pci::walk(|address, header| {
        if found.is_none()
            && matches!(header.layout, kitty_pci::Layout::Endpoint(_))
            && (header.class, header.subclass, header.programming_interface) == (1, 8, 2)
        {
            found = Some(address);
        }
    })
    .map_err(|_| "PCI scan")?;
    let address = found.ok_or("no NVMe fixture")?;
    let address = PciAddress::new(address.bus, address.device, address.function)
        .map_err(|_| "PCI address")?;
    let mut function = claim(address).map_err(|_| "PCI claim")?;
    if function.bus_master_enabled() != Ok(false) {
        return Err("bus mastering enabled before setup");
    }
    let registers = match function.map_bar(0) {
        Ok(registers) => registers,
        Err(BarError::Interrupts) => {
            if function.bus_master_enabled() != Ok(false) {
                return Err("protected BAR enabled bus mastering");
            }
            crate::console::debug_print(format_args!(
                "[nvme] shared MSI-X BAR refused; bus mastering disabled\n"
            ));
            return Ok(());
        }
        Err(_) => return Err("BAR0 mapping"),
    };
    disable(&registers, POLLS).map_err(|_| "initial disable")?;
    let before = stats();
    let memory = function
        .alloc_dma(ADMIN_DMA_BYTES, DmaReach::Below4G)
        .map_err(|_| "DMA allocation")?;
    let mut queue = match AdminQueue::new(memory) {
        Ok(queue) => queue,
        Err((memory, _)) => {
            function
                .free_dma(memory)
                .map_err(|_| "DMA free after construction failure")?;
            return Err("DMA queue construction");
        }
    };
    #[cfg(feature = "selftest-nvme-read")]
    let mut read_memory = match function.alloc_dma(kitty_nvme::IO_DMA_BYTES, DmaReach::Below4G) {
        Ok(memory) => Some(memory),
        Err(_) => {
            function
                .free_dma(queue.into_dma())
                .map_err(|_| "DMA free after second allocation failure")?;
            return Err("I/O DMA allocation");
        }
    };
    #[cfg(feature = "selftest-nvme-read")]
    let mut read_queue = None;
    #[cfg(all(
        feature = "selftest-nvme-read",
        not(any(feature = "selftest-nvme-storage", feature = "selftest-nvme-fat-write"))
    ))]
    let mut native_bytes = 0;
    #[cfg(feature = "selftest-nvme-storage")]
    let mut header_copy = None;
    let tested = (|| {
        queue
            .configure(&registers, registers.len())
            .map_err(|_| "queue configuration")?;
        function
            .enable_bus_master()
            .map_err(|_| "bus mastering enable")?;
        queue
            .start(&registers, POLLS)
            .map_err(|_| "controller start")?;
        let mut out = [0; 4096];
        for iteration in 0..40 {
            if iteration % 2 == 0 {
                queue
                    .identify_controller(&registers, &mut out, POLLS)
                    .map_err(|_| "Identify Controller")?;
                if &out[4..15] != b"kitty-admin" {
                    return Err("controller serial");
                }
            } else {
                queue
                    .identify_namespace(&registers, 1, &mut out, POLLS)
                    .map_err(|_| "Identify Namespace")?;
                let geometry = Namespace::from_identify(&out).map_err(|_| "namespace geometry")?;
                if !cfg!(any(
                    feature = "selftest-nvme-storage",
                    feature = "selftest-nvme-fat-write"
                )) && (!matches!(geometry.sector_bytes(), 512 | 4096)
                    || geometry.sector_count() * u64::from(geometry.sector_bytes())
                        != 2 * 1024 * 1024)
                {
                    return Err("fixture geometry");
                }
            }
        }
        #[cfg(feature = "selftest-nvme-read")]
        {
            let geometry = Namespace::from_identify(&out).map_err(|_| "I/O geometry")?;
            #[cfg(not(any(
                feature = "selftest-nvme-storage",
                feature = "selftest-nvme-fat-write"
            )))]
            {
                native_bytes = geometry.sector_bytes();
            }
            let memory = read_memory.take().ok_or("I/O DMA missing")?;
            let data = match kitty_nvme::ReadQueue::new(memory, 1, geometry) {
                Ok(data) => data,
                Err((memory, _)) => {
                    read_memory = Some(memory);
                    return Err("I/O queue construction");
                }
            };
            read_queue = Some(data);
            let data = read_queue.as_mut().ok_or("I/O queue missing")?;
            queue
                .create_io_queues(&registers, data, POLLS)
                .map_err(|_| "create I/O queues")?;
            #[cfg(not(any(
                feature = "selftest-nvme-storage",
                feature = "selftest-nvme-fat-write"
            )))]
            verify_reads(data, &registers)?;
            #[cfg(all(
                feature = "selftest-nvme-write",
                not(any(feature = "selftest-nvme-storage", feature = "selftest-nvme-fat-write"))
            ))]
            {
                let mut writer = read_queue
                    .take()
                    .ok_or("write queue missing")?
                    .into_writable();
                let result = verify_writes(&mut writer, &registers);
                read_memory = Some(writer.into_dma());
                result?;
            }
            #[cfg(all(
                feature = "selftest-nvme-fat-write",
                not(feature = "selftest-nvme-storage")
            ))]
            {
                let mut writer = read_queue
                    .take()
                    .ok_or("FAT write queue missing")?
                    .into_writable();
                let result = fat_write::verify(&mut writer, &registers);
                read_memory = Some(writer.into_dma());
                result?;
            }
            #[cfg(feature = "selftest-nvme-storage")]
            {
                crate::console::debug_print(format_args!(
                    "[nvme] native filesystem sectors: {} bytes\n",
                    geometry.sector_bytes()
                ));
                header_copy = Some(super::storage_test::verify(SectorSource {
                    queue: core::cell::RefCell::new(data),
                    registers: &registers,
                    geometry,
                })?);
            }
        }
        Ok(())
    })();
    // Cleanup on success and on any command/configuration failure. A failed
    // disable retains the grant, rather than returning possibly active DMA.
    let stopped = disable(&registers, POLLS);
    let disabled = function.disable_bus_master();
    if stopped.is_err() || disabled.is_err() {
        return Err("controller quiescence");
    }
    function
        .free_dma(queue.into_dma())
        .map_err(|_| "DMA free")?;
    #[cfg(feature = "selftest-nvme-read")]
    {
        if let Some(data) = read_queue {
            read_memory = Some(data.into_dma());
        }
        if let Some(memory) = read_memory {
            function.free_dma(memory).map_err(|_| "I/O DMA free")?;
        }
    }
    if stats() != before
        || function.bus_master_enabled() != Ok(false)
        || function.enable_bus_master() != Err(DmaError::Retired)
    {
        return Err("DMA teardown/retirement");
    }
    #[cfg(any(feature = "selftest-nvme-storage", feature = "selftest-nvme-write"))]
    crate::console::debug_print(format_args!(
        "[nvme] teardown verified: admin and I/O DMA freed\n"
    ));
    tested?;
    #[cfg(feature = "selftest-nvme-storage")]
    if let Some(copy) = header_copy {
        crate::console::debug_print(format_args!(
            "[nvme] GPT/FAT32 read verified ({copy:?} GPT)\n"
        ));
    } else {
        return Err("missing GPT verification");
    }
    crate::console::debug_print(format_args!(
        "[nvme] admin verified: 40 Identify commands, SQ/CQ reused, namespace geometry, DMA freed after disable\n"
    ));
    #[cfg(all(
        feature = "selftest-nvme-read",
        not(any(feature = "selftest-nvme-storage", feature = "selftest-nvme-fat-write"))
    ))]
    crate::console::debug_print(format_args!(
        "[nvme] reads verified: 25 sectors, {native_bytes}-byte native LBA, rings reused, DMA freed after disable\n"
    ));
    Ok(())
}

#[cfg(all(
    feature = "selftest-nvme-read",
    not(any(feature = "selftest-nvme-storage", feature = "selftest-nvme-fat-write"))
))]
fn verify_reads<M: kitty_hal::DmaMemory>(
    queue: &mut kitty_nvme::ReadQueue<M>,
    registers: &impl kitty_hal::RegisterBlock,
) -> Result<(), &'static str> {
    let geometry = queue.geometry();
    let bytes = geometry.sector_bytes() as usize;
    let mut out = [0xa5; 4096];
    for lba in [geometry.sector_count(), u64::MAX] {
        if queue.read_sector(registers, lba, &mut out[..bytes], POLLS)
            != Err(kitty_nvme::AdminError::Bounds)
        {
            return Err("I/O bounds");
        }
    }
    if queue.read_sector(registers, 0, &mut out[..bytes - 1], POLLS)
        != Err(kitty_nvme::AdminError::Bounds)
        || out != [0xa5; 4096]
    {
        return Err("I/O output bounds");
    }
    for _ in 0..2 {
        for lba in 0..12 {
            queue
                .read_sector(registers, lba, &mut out[..bytes], POLLS)
                .map_err(|_| "NVM Read")?;
            if out[..bytes]
                .iter()
                .enumerate()
                .any(|(index, byte)| *byte != ((lba * 17 + index as u64) % 251) as u8)
            {
                return Err("sector contents");
            }
        }
    }
    queue
        .read_sector(
            registers,
            geometry.sector_count() - 1,
            &mut out[..bytes],
            POLLS,
        )
        .map_err(|_| "last LBA read")?;
    if out[..bytes] != [0; 4096][..bytes] {
        return Err("last sector contents");
    }
    Ok(())
}

#[cfg(feature = "selftest-nvme-storage")]
struct SectorSource<'a, M, R> {
    queue: core::cell::RefCell<&'a mut kitty_nvme::ReadQueue<M>>,
    registers: &'a R,
    geometry: Namespace,
}
#[cfg(feature = "selftest-nvme-storage")]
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
        let mut queue = self
            .queue
            .try_borrow_mut()
            .map_err(|_| kitty_storage::ReadError)?;
        let geometry = queue.geometry();
        let bytes = geometry.sector_bytes() as usize;
        if !out.len().is_multiple_of(bytes)
            || first
                .checked_add((out.len() / bytes) as u64)
                .is_none_or(|end| end > geometry.sector_count())
        {
            return Err(kitty_storage::ReadError);
        }
        for (index, sector) in out.chunks_exact_mut(bytes).enumerate() {
            queue
                .read_sector(self.registers, first + index as u64, sector, POLLS)
                .map_err(|_| kitty_storage::ReadError)?;
        }
        Ok(())
    }
}

#[cfg(all(
    feature = "selftest-nvme-write",
    not(any(feature = "selftest-nvme-storage", feature = "selftest-nvme-fat-write"))
))]
fn verify_writes<M: kitty_hal::DmaMemory>(
    queue: &mut kitty_nvme::WriteQueue<M>,
    registers: &impl kitty_hal::RegisterBlock,
) -> Result<(), &'static str> {
    let geometry = queue.geometry();
    let bytes = geometry.sector_bytes() as usize;
    let mut input = [0; 4096];
    for lba in [geometry.sector_count(), u64::MAX] {
        if queue.write_sector(registers, lba, &input[..bytes], POLLS)
            != Err(kitty_nvme::AdminError::Bounds)
        {
            return Err("write LBA bounds");
        }
    }
    if queue.write_sector(registers, 0, &input[..bytes - 1], POLLS)
        != Err(kitty_nvme::AdminError::Bounds)
    {
        return Err("write payload bounds");
    }
    if cfg!(feature = "selftest-nvme-write-refused") {
        if !matches!(
            queue.write_sector(registers, 0, &input[..bytes], POLLS),
            Err(kitty_nvme::AdminError::DeviceStatus(_))
        ) || queue.flush(registers, POLLS) != Err(kitty_nvme::AdminError::Poisoned)
        {
            return Err("read-only namespace accepted write or retried");
        }
        crate::console::debug_print(format_args!(
            "[nvme] read-only write refused: device status, queue poisoned\n"
        ));
        return Ok(());
    }
    let mut out = [0; 4096];
    for lba in (0..12)
        .cycle()
        .take(24)
        .chain(core::iter::once(geometry.sector_count() - 1))
    {
        for (index, byte) in input[..bytes].iter_mut().enumerate() {
            *byte = ((0x91 + lba * 13 + index as u64) % 251) as u8;
        }
        queue
            .write_sector(registers, lba, &input[..bytes], POLLS)
            .map_err(|_| "NVM Write")?;
        queue.flush(registers, POLLS).map_err(|_| "NVM Flush")?;
        queue
            .read_sector(registers, lba, &mut out[..bytes], POLLS)
            .map_err(|_| "write read-back")?;
        if out[..bytes] != input[..bytes] {
            return Err("write contents");
        }
    }
    verify_byte_writes(queue, registers)?;
    crate::console::debug_print(format_args!(
        "[nvme] writes verified: 25 sectors, {}-byte native LBA, flush and read-back\n",
        bytes
    ));
    Ok(())
}

#[cfg(all(
    feature = "selftest-nvme-write",
    not(any(feature = "selftest-nvme-storage", feature = "selftest-nvme-fat-write"))
))]
#[inline(never)]
fn verify_byte_writes<M: kitty_hal::DmaMemory>(
    queue: &mut kitty_nvme::WriteQueue<M>,
    registers: &impl kitty_hal::RegisterBlock,
) -> Result<(), &'static str> {
    use kitty_storage::{ReadAt, WriteAt};
    let geometry = queue.geometry();
    let bytes = u64::from(geometry.sector_bytes());
    let source = WritableSource {
        queue: core::cell::RefCell::new(queue),
        registers,
        geometry,
    };
    let mut writer = kitty_storage::SectorWriter::new(source).map_err(|_| "writable geometry")?;
    let input = [0x6a; 4096];
    writer
        .write_all_at(bytes - 3, b"kitty-storage!")
        .map_err(|_| "partial byte write")?;
    writer
        .write_all_at(2 * bytes, &input)
        .map_err(|_| "aligned byte write")?;
    writer.flush().map_err(|_| "byte view flush")?;
    let mut out = [0; 4096];
    writer
        .read_exact_at(bytes - 3, &mut out[..14])
        .map_err(|_| "partial byte read-back")?;
    if &out[..14] != b"kitty-storage!" {
        return Err("partial byte contents");
    }
    writer
        .read_exact_at(2 * bytes, &mut out)
        .map_err(|_| "aligned byte read-back")?;
    if out != input {
        return Err("aligned byte contents");
    }
    crate::console::debug_print(format_args!(
        "[storage] writable byte view verified: partial sectors, batched writes, flush\n"
    ));
    Ok(())
}

#[cfg(all(
    feature = "selftest-nvme-write",
    not(feature = "selftest-nvme-storage")
))]
struct WritableSource<'a, M, R> {
    queue: core::cell::RefCell<&'a mut kitty_nvme::WriteQueue<M>>,
    registers: &'a R,
    geometry: Namespace,
}
#[cfg(all(
    feature = "selftest-nvme-write",
    not(feature = "selftest-nvme-storage")
))]
impl<M, R> WritableSource<'_, M, R> {
    fn valid(&self, first: u64, length: usize) -> bool {
        let bytes = self.geometry.sector_bytes() as usize;
        length.is_multiple_of(bytes)
            && first
                .checked_add((length / bytes) as u64)
                .is_some_and(|end| end <= self.geometry.sector_count())
    }
}
#[cfg(all(
    feature = "selftest-nvme-write",
    not(feature = "selftest-nvme-storage")
))]
impl<M: kitty_hal::DmaMemory, R: kitty_hal::RegisterBlock> kitty_storage::ReadSectors
    for WritableSource<'_, M, R>
{
    fn sector_bytes(&self) -> u32 {
        self.geometry.sector_bytes()
    }
    fn sector_count(&self) -> u64 {
        self.geometry.sector_count()
    }
    fn read_sectors(&self, first: u64, out: &mut [u8]) -> Result<(), kitty_storage::ReadError> {
        if !self.valid(first, out.len()) {
            return Err(kitty_storage::ReadError);
        }
        let mut queue = self
            .queue
            .try_borrow_mut()
            .map_err(|_| kitty_storage::ReadError)?;
        for (index, sector) in out
            .chunks_exact_mut(self.geometry.sector_bytes() as usize)
            .enumerate()
        {
            queue
                .read_sector(self.registers, first + index as u64, sector, POLLS)
                .map_err(|_| kitty_storage::ReadError)?;
        }
        Ok(())
    }
}
#[cfg(all(
    feature = "selftest-nvme-write",
    not(feature = "selftest-nvme-storage")
))]
impl<M: kitty_hal::DmaMemory, R: kitty_hal::RegisterBlock> kitty_storage::WriteSectors
    for WritableSource<'_, M, R>
{
    fn write_sectors(&mut self, first: u64, input: &[u8]) -> Result<(), kitty_storage::WriteError> {
        if !self.valid(first, input.len()) {
            return Err(kitty_storage::WriteError::Bounds);
        }
        for (index, sector) in input
            .chunks_exact(self.geometry.sector_bytes() as usize)
            .enumerate()
        {
            self.queue
                .get_mut()
                .write_sector(self.registers, first + index as u64, sector, POLLS)
                .map_err(|_| kitty_storage::WriteError::Io)?;
        }
        Ok(())
    }
    fn flush(&mut self) -> Result<(), kitty_storage::WriteError> {
        self.queue
            .get_mut()
            .flush(self.registers, POLLS)
            .map_err(|_| kitty_storage::WriteError::Io)
    }
}
