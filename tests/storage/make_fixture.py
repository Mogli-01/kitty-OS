"""Generate synthetic GPT/FAT32 disk or USTAR fixtures for storage tests."""

import argparse
from dataclasses import dataclass
import struct
import tarfile
import tempfile
from pathlib import Path
from uuid import UUID
from zlib import crc32

PARTITION_START = 64
FAT_RESERVED = 32
FAT_SECTORS = 512
FAT_COPIES = 2
DATA_START = FAT_RESERVED + FAT_COPIES * FAT_SECTORS
VOLUME_SECTORS = DATA_START + 65_525  # Minimum cluster count for FAT32.
PARTITION_END = PARTITION_START + VOLUME_SECTORS - 1
GPT_ENTRIES = 128
GPT_ENTRY = struct.Struct("<16s16sQQQ72s")
GPT_HEADER = struct.Struct("<8sIIIIQQQQ16sQIII")


@dataclass(frozen=True)
class Geometry:
    sector_bytes: int = 512

    def __post_init__(self):
        if self.sector_bytes not in (512, 1024, 2048, 4096):
            raise ValueError("unsupported native sector size")

    @property
    def table_sectors(self):
        return GPT_ENTRIES * GPT_ENTRY.size // self.sector_bytes

    @property
    def last_lba(self):
        return PARTITION_END + self.table_sectors + 1

    @property
    def image_bytes(self):
        return (self.last_lba + 1) * self.sector_bytes


def write_at(image, geometry, lba, data):
    image.seek(lba * geometry.sector_bytes)
    image.write(data)


def write_gpt(image, geometry, backup_only, read_only=False):
    mbr = bytearray(geometry.sector_bytes)
    mbr[450] = 0xEE
    struct.pack_into("<II", mbr, 454, 1, geometry.last_lba)
    mbr[510:512] = b"\x55\xaa"
    write_at(image, geometry, 0, mbr)

    entries = bytearray(GPT_ENTRIES * GPT_ENTRY.size)
    GPT_ENTRY.pack_into(
        entries, 0,
        UUID("c12a7328-f81f-11d2-ba4b-00a0c93ec93b").bytes_le,
        UUID("09072951-c11f-470b-9060-40336baebdf7").bytes_le,
        PARTITION_START, PARTITION_END, (1 << 60) if read_only else 0, "kitty-fixture".encode("utf-16le"),
    )
    disk_id = UUID("16d507dc-a873-4059-81d4-b6aee0e43e53").bytes_le
    for current, alternate, table in (
        (1, geometry.last_lba, 2),
        (geometry.last_lba, 1, geometry.last_lba - geometry.table_sectors),
    ):
        if backup_only and current == 1:
            continue
        header = bytearray(geometry.sector_bytes)
        GPT_HEADER.pack_into(
            header, 0, b"EFI PART", 0x10000, GPT_HEADER.size, 0, 0,
            current, alternate, 2 + geometry.table_sectors, PARTITION_END,
            disk_id, table, GPT_ENTRIES, GPT_ENTRY.size, crc32(entries),
        )
        struct.pack_into("<I", header, 16, crc32(header[:GPT_HEADER.size]))
        write_at(image, geometry, current, header)
        write_at(image, geometry, table, entries)


def write_fat32(image, geometry, cross_linked=False, dirty=False, mirror_mismatch=False, read_only=False, unarchived=False):
    sector = geometry.sector_bytes
    boot = bytearray(sector)
    struct.pack_into("<HBHB", boot, 11, sector, 1, FAT_RESERVED, FAT_COPIES)
    boot[21] = 0xF8
    struct.pack_into("<III", boot, 28, PARTITION_START, VOLUME_SECTORS, FAT_SECTORS)
    struct.pack_into("<I", boot, 44, 2)
    boot[510:512] = b"\x55\xaa"
    write_at(image, geometry, PARTITION_START, boot)

    end_of_chain = 0x0FFFFFFF
    fat = bytearray(sector)
    # Root 2 is one cluster. KITTY.TXT occupies the non-consecutive chain 3 -> 7 -> 4.
    for cluster, value in (
        (0, 0x0FFFFFF8), (1, end_of_chain & ~(1 << 27) if dirty else end_of_chain), (2, end_of_chain),
        (3, 7), (7, 4), (4, end_of_chain),
    ):
        struct.pack_into("<I", fat, cluster * 4, value)
    for copy in range(FAT_COPIES):
        contents = bytearray(fat)
        if mirror_mismatch and copy == 1:
            struct.pack_into("<I", contents, 8 * 4, end_of_chain)
        write_at(image, geometry, PARTITION_START + FAT_RESERVED + copy * FAT_SECTORS, contents)

    root = bytearray(sector)
    root[:11] = b"KITTY   TXT"
    root[11] = (0 if unarchived else 0x20) | (1 if read_only else 0)
    struct.pack_into("<HI", root, 26, 3, 2 * sector + 4)
    if cross_linked:
        root[32:64] = root[:32]
        root[32:43] = b"ALIAS   TXT"
    data_lba = PARTITION_START + DATA_START
    write_at(image, geometry, data_lba, root)
    write_at(image, geometry, data_lba + 1, b"A" * sector)
    write_at(image, geometry, data_lba + 5, b"B" * sector)
    write_at(image, geometry, data_lba + 2, b"C" * 4)


def populate(image, geometry, args):
    image.truncate(geometry.image_bytes)
    write_gpt(image, geometry, args.backup_only, args.read_only_partition)
    write_fat32(image, geometry, args.cross_linked, args.dirty, args.mirror_mismatch, args.read_only_file, args.unarchived)
    image.seek(0)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("--raw", action="store_true", help="write a sparse raw disk instead of USTAR")
    parser.add_argument("--dirty", action="store_true", help="clear FAT clean-shutdown in both copies")
    parser.add_argument("--mirror-mismatch", action="store_true", help="change an unused entry in the second FAT")
    parser.add_argument("--read-only-file", action="store_true", help="set READ_ONLY on KITTY.TXT")
    parser.add_argument("--read-only-partition", action="store_true", help="set GPT attribute bit 60")
    parser.add_argument("--unarchived", action="store_true", help="clear ARCHIVE on KITTY.TXT")
    parser.add_argument("--cross-linked", action="store_true", help="add a second file referencing the same clusters")
    parser.add_argument("--backup-only", action="store_true", help="omit the primary GPT")
    parser.add_argument("--sector-bytes", type=int, choices=(512, 1024, 2048, 4096), default=512)
    args = parser.parse_args()
    geometry = Geometry(args.sector_bytes)
    if args.raw:
        # Write metadata directly at its offsets. Native 4 KiB FAT32 needs a
        # large logical image; holes keep its zero data cheap on the host.
        with args.archive.open("w+b") as image:
            populate(image, geometry, args)
        return
    with tempfile.TemporaryFile(dir=args.archive.parent) as image:
        populate(image, geometry, args)
        entry = tarfile.TarInfo("test/storage.img")
        entry.size = geometry.image_bytes
        with tarfile.open(args.archive, "w", format=tarfile.USTAR_FORMAT) as archive:
            archive.addfile(entry, image)


if __name__ == "__main__":
    main()
