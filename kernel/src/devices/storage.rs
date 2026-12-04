//! Selects a read-only boot disk without exposing transport to the VFS.

use kitty_storage::{ReadError, ReadSectors};

#[derive(Clone, Copy)]
pub struct Disk(Backend);

#[derive(Clone, Copy)]
enum Backend {
    Virtio(super::virtio_block::Disk),
    #[cfg(feature = "ahci-disk-fs")]
    Ahci(super::ahci_block::Disk),
    #[cfg(feature = "nvme-disk-fs")]
    Nvme(super::nvme_block::Disk),
}

pub fn disk() -> Option<Disk> {
    if let Some(device) = super::virtio_block::disk() {
        return Some(Disk(Backend::Virtio(device)));
    }
    #[cfg(feature = "ahci-disk-fs")]
    if let Some(device) = super::ahci_block::disk() {
        return Some(Disk(Backend::Ahci(device)));
    }
    #[cfg(feature = "nvme-disk-fs")]
    if let Some(device) = super::nvme_block::disk() {
        return Some(Disk(Backend::Nvme(device)));
    }
    None
}

#[cfg(feature = "selftest-disk-fs")]
impl Disk {
    pub fn shutdown(self) -> Result<(), ReadError> {
        match self.0 {
            Backend::Virtio(_) => super::virtio_block::shutdown().map_err(|_| ReadError),
            #[cfg(feature = "ahci-disk-fs")]
            Backend::Ahci(device) => device.shutdown(),
            #[cfg(feature = "nvme-disk-fs")]
            Backend::Nvme(device) => device.shutdown(),
        }
    }
}

impl ReadSectors for Disk {
    fn sector_bytes(&self) -> u32 {
        match &self.0 {
            Backend::Virtio(device) => device.sector_bytes(),
            #[cfg(feature = "ahci-disk-fs")]
            Backend::Ahci(device) => device.sector_bytes(),
            #[cfg(feature = "nvme-disk-fs")]
            Backend::Nvme(device) => device.sector_bytes(),
        }
    }

    fn sector_count(&self) -> u64 {
        match &self.0 {
            Backend::Virtio(device) => device.sector_count(),
            #[cfg(feature = "ahci-disk-fs")]
            Backend::Ahci(device) => device.sector_count(),
            #[cfg(feature = "nvme-disk-fs")]
            Backend::Nvme(device) => device.sector_count(),
        }
    }

    fn read_sectors(&self, first: u64, out: &mut [u8]) -> Result<(), ReadError> {
        match &self.0 {
            Backend::Virtio(device) => device.read_sectors(first, out),
            #[cfg(feature = "ahci-disk-fs")]
            Backend::Ahci(device) => device.read_sectors(first, out),
            #[cfg(feature = "nvme-disk-fs")]
            Backend::Nvme(device) => device.read_sectors(first, out),
        }
    }
}
