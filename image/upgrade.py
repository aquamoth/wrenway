"""Stage a trusted Wrenway install image on an offline x86-64 disk."""

import argparse
import fcntl
import hashlib
import os
import re
import shutil
import stat
import subprocess
import tempfile
from dataclasses import dataclass
from pathlib import Path

ESP = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b"
USR = "8484680c-9521-48c6-9c11-b0720656f69e"
VERITY = "77ff5f63-e7b6-4633-acf4-1565b864c0e6"
VAR = "4d21b016-b534-45c2-a9fb-5c16e091fd2d"
LINUX = "::/EFI/Linux/"
PENDING = LINUX + "wrenway.pending"


def require(ok, message):
    if not ok:
        raise SystemExit(message)


def run(*args):
    return subprocess.check_output(args, text=True)


@dataclass
class Partition:
    number: int
    start: int
    size: int
    guid: str
    kind: str
    name: str


def layout(path, expected):
    rows = run("partx", "-gr", "-o", "NR,START,SECTORS,UUID,TYPE,NAME", path)
    result = []
    end = 34 * 512
    for line in rows.splitlines():
        n, start, count, guid, kind, name = line.split()
        part = Partition(int(n), int(start) * 512, int(count) * 512, guid, kind, name)
        require(
            part.number == len(result) + 1 and part.start >= end and part.size > 0,
            "Unexpected partition order",
        )
        end = part.start + part.size
        result.append(part)
    require([p.kind for p in result] == expected, f"Unexpected disk layout on {path}")
    require(len({p.guid for p in result}) == len(result), "Duplicate partition UUID")
    return result


def root_hash(pair):
    return "".join(p.guid.replace("-", "") for p in pair)


def entries(fat):
    return run("mdir", "-b", "-i", fat, LINUX).splitlines()


def cmdline(kernel):
    # Only trust the command-line section, not unrelated strings in the payload.
    path = kernel.with_suffix(".cmdline")
    run(
        "objcopy",
        "--dump-section",
        f".cmdline={path}",
        kernel,
        kernel.with_suffix(".copy"),
    )
    return path.read_bytes().rstrip(b"\0").split()


def current(fat, slots, tmp):
    # The factory entry has the kernel version in its name. Our entries use
    # increasing generations, with the boot counter removed only on success.
    good = []
    old = {}
    for entry in entries(fat):
        if entry == PENDING:
            # An interrupted staging copy has no .efi extension and cannot boot.
            continue
        match = re.fullmatch(
            r"wrenway-(.+)-([0-9a-f]{64})(\+0-1)?\.efi", Path(entry).name
        )
        require(match, "Unrecognised boot entry or a trial is still pending")
        version, digest, spent = match.groups()
        require(digest in slots and digest not in old, "Boot entry and disk disagree")
        old[digest] = entry
        if not spent:
            generation = int(version) if version.isdecimal() else 0
            good.append((generation, digest))
    require(
        good and len({n for n, _ in good}) == len(good),
        "No unambiguous working image",
    )
    generation, active = max(good)
    run("mcopy", "-i", fat, old[active], tmp / "active.efi")
    require(
        ("usrhash=" + active).encode() in cmdline(tmp / "active.efi"),
        "Wrong active kernel",
    )
    inactive = next(key for key in slots if key != active)
    return max(1000000, generation + 1), slots[inactive], old.get(inactive)


def copy_partition(src, dst, source, target):
    src.seek(source.start)
    dst.seek(target.start)
    left = source.size
    digest = hashlib.sha256()
    while left:
        data = src.read(min(left, 1024**2))
        require(data, "Short image")
        dst.write(data)
        digest.update(data)
        left -= len(data)
    dst.flush()
    os.fsync(dst.fileno())
    dst.seek(target.start)
    check = hashlib.sha256()
    left = source.size
    while left:
        data = dst.read(min(left, 1024**2))
        require(data, "Short readback")
        check.update(data)
        left -= len(data)
    require(check.digest() == digest.digest(), "Partition readback failed")


def stage(image, disk, dst, tmp):
    esp, *pair = layout(image, [ESP, USR, VERITY])
    parts = layout(disk, [ESP, USR, VERITY, USR, VERITY, VAR])
    require(
        parts[-1].name == "wrenway-var" and parts[0].size == 512 * 1024**2,
        "Expected a Wrenway installation",
    )
    require(
        [p.size for p in parts[1:5]] == [2048 * 1024**2, 64 * 1024**2] * 2,
        "Unexpected slot sizes",
    )
    slots = {root_hash(p): p for p in (parts[1:3], parts[3:5])}
    fat = f"{disk}@@{parts[0].start}"
    generation, target, previous = current(fat, slots, tmp)
    require(all(p.size <= q.size for p, q in zip(pair, target)), "Image too large")
    require(
        not {p.guid for p in pair}.intersection(
            p.guid for p in parts if p not in target
        ),
        "Image already active or conflicting UUID",
    )
    digest = root_hash(pair)
    media = f"{image}@@{esp.start}"
    (entry,) = entries(media)
    kernel = tmp / "new.efi"
    run("mcopy", "-i", media, entry, kernel)
    options = cmdline(kernel)
    require(
        b"wrenway.ab=1" in options and ("usrhash=" + digest).encode() in options,
        "Image lacks trial boot support",
    )
    require(
        (b"systemd.getty_auto=1" in options)
        == (b"systemd.getty_auto=1" in cmdline(tmp / "active.efi")),
        "Debug and shipped profiles differ",
    )
    # Never leave a bootable entry pointing to a partially rewritten slot.
    if previous:
        run("mdel", "-i", fat, previous)
        os.fsync(dst.fileno())
    gpt = ["sgdisk"]
    with image.open("rb") as src:
        for p, q in zip(pair, target):
            copy_partition(src, dst, p, q)
            gpt.extend(
                [
                    f"-u{q.number}:{p.guid}",
                    f"-c{q.number}:{p.name}",
                    f"-A{q.number}:set:60",
                ]
            )
    run(*gpt, disk)
    updated = layout(disk, [ESP, USR, VERITY, USR, VERITY, VAR])
    for old, new in zip(parts, updated):
        if old in target:
            expected = pair[target.index(old)]
            require(
                (old.start, old.size, expected.guid) == (new.start, new.size, new.guid),
                "Slot update failed",
            )
        else:
            require(old == new, "Unexpected partition change")
    os.fsync(dst.fileno())
    # Publish last, by renaming within the ESP after verifying the copy.
    run("mcopy", "-o", "-i", fat, kernel, PENDING)
    os.fsync(dst.fileno())
    run("mcopy", "-i", fat, PENDING, tmp / "check.efi")
    require(
        (tmp / "check.efi").read_bytes() == kernel.read_bytes(),
        "Kernel readback failed",
    )
    trial = f"{LINUX}wrenway-{generation}-{digest}+1.efi"
    run("mren", "-i", fat, PENDING, trial)
    os.fsync(dst.fileno())
    print("Staged one trial boot:", trial)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image", type=Path)
    parser.add_argument(
        "--sha256", required=True, help="expected digest from the trusted build"
    )
    parser.add_argument(
        "--offline-disk",
        required=True,
        type=Path,
        help="unmounted whole disk or powered-off raw guest disk",
    )
    args = parser.parse_args()
    disk = args.offline_disk.resolve(strict=True)
    require(
        args.image.is_file() and not disk.samefile(args.image),
        "Supply a separate install image",
    )
    if not shutil.which("mcopy"):
        os.environ["PATH"] += ":" + str(
            Path.home() / ".cache/wrenway/tools/mkosi-v26-trixie/usr/bin"
        )
    with tempfile.TemporaryDirectory() as name:
        tmp = Path(name)
        image = tmp / "stick.raw"
        shutil.copyfile(args.image, image)
        with image.open("rb") as src:
            require(
                hashlib.file_digest(src, "sha256").hexdigest() == args.sha256,
                "Image checksum mismatch",
            )
        # Linux refuses O_EXCL on a mounted block device, including a mounted
        # child partition. Lock regular files against a running QEMU too.
        require(disk.is_file() or disk.is_block_device(), "Expected a disk")
        with os.fdopen(os.open(disk, os.O_RDWR | os.O_EXCL), "r+b") as dst:
            if stat.S_ISREG(os.fstat(dst.fileno()).st_mode):
                fcntl.lockf(dst, fcntl.LOCK_EX | fcntl.LOCK_NB)
            else:
                require(
                    run("blockdev", "--getss", disk).strip() == "512",
                    "Expected 512-byte sectors",
                )
            stage(image, disk, dst, tmp)


if __name__ == "__main__":
    main()
