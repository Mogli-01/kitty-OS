"""Generate a GPT/FAT32 disk or USTAR fixture for read-only QEMU tests."""

import argparse
import struct
import tarfile
import tempfile
from pathlib import Path
from uuid import UUID
from zlib import crc32

SECTOR = 512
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
TABLE_SECTORS = GPT_ENTRIES * GPT_ENTRY.size // SECTOR
LAST_LBA = PARTITION_END + TABLE_SECTORS + 1
IMAGE_BYTES = (LAST_LBA + 1) * SECTOR


def write_at(image, lba, data):
    image.seek(lba * SECTOR)
    image.write(data)


def write_gpt(image, backup_only):
    mbr = bytearray(SECTOR)
    mbr[450] = 0xEE
    struct.pack_into("<II", mbr, 454, 1, LAST_LBA)
    mbr[510:] = b"\x55\xaa"
    write_at(image, 0, mbr)

    entries = bytearray(GPT_ENTRIES * GPT_ENTRY.size)
    GPT_ENTRY.pack_into(
        entries, 0,
        UUID("c12a7328-f81f-11d2-ba4b-00a0c93ec93b").bytes_le,
        UUID("09072951-c11f-470b-9060-40336baebdf7").bytes_le,
        PARTITION_START, PARTITION_END, 0, "kitty-fixture".encode("utf-16le"),
    )
    disk_id = UUID("16d507dc-a873-4059-81d4-b6aee0e43e53").bytes_le
    for current, alternate, table in ((1, LAST_LBA, 2), (LAST_LBA, 1, LAST_LBA - TABLE_SECTORS)):
        if backup_only and current == 1:
            continue
        header = bytearray(SECTOR)
        GPT_HEADER.pack_into(
            header, 0, b"EFI PART", 0x10000, GPT_HEADER.size, 0, 0,
            current, alternate, 2 + TABLE_SECTORS, PARTITION_END,
            disk_id, table, GPT_ENTRIES, GPT_ENTRY.size, crc32(entries),
        )
        struct.pack_into("<I", header, 16, crc32(header[:GPT_HEADER.size]))
        write_at(image, current, header)
        write_at(image, table, entries)


def write_fat32(image):
    boot = bytearray(SECTOR)
    struct.pack_into("<HBHB", boot, 11, SECTOR, 1, FAT_RESERVED, FAT_COPIES)
    boot[21] = 0xF8
    struct.pack_into("<III", boot, 28, PARTITION_START, VOLUME_SECTORS, FAT_SECTORS)
    struct.pack_into("<I", boot, 44, 2)
    boot[510:] = b"\x55\xaa"
    write_at(image, PARTITION_START, boot)

    end_of_chain = 0x0FFFFFFF
    fat = bytearray(SECTOR)
    # Root 2 is one cluster. KITTY.TXT occupies the non-consecutive chain 3 -> 7 -> 4.
    for cluster, value in (
        (0, 0x0FFFFFF8), (1, end_of_chain), (2, end_of_chain),
        (3, 7), (7, 4), (4, end_of_chain),
    ):
        struct.pack_into("<I", fat, cluster * 4, value)
    for copy in range(FAT_COPIES):
        write_at(image, PARTITION_START + FAT_RESERVED + copy * FAT_SECTORS, fat)

    root = bytearray(SECTOR)
    root[:11] = b"KITTY   TXT"
    root[11] = 0x20
    struct.pack_into("<HI", root, 26, 3, 2 * SECTOR + 4)
    data_lba = PARTITION_START + DATA_START
    write_at(image, data_lba, root)
    write_at(image, data_lba + 1, b"A" * SECTOR)
    write_at(image, data_lba + 5, b"B" * SECTOR)
    write_at(image, data_lba + 2, b"C" * 4)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("--raw", action="store_true", help="write a raw disk instead of USTAR")
    parser.add_argument("--backup-only", action="store_true", help="omit the primary GPT")
    args = parser.parse_args()
    with tempfile.TemporaryFile(dir=args.archive.parent) as image:
        image.truncate(IMAGE_BYTES)
        write_gpt(image, args.backup_only)
        write_fat32(image)
        image.seek(0)
        if args.raw:
            with args.archive.open("wb") as disk:
                while chunk := image.read(1024 * 1024):
                    disk.write(chunk)
            return
        entry = tarfile.TarInfo("test/storage.img")
        entry.size = IMAGE_BYTES
        with tarfile.open(args.archive, "w", format=tarfile.USTAR_FORMAT) as archive:
            archive.addfile(entry, image)


if __name__ == "__main__":
    main()
