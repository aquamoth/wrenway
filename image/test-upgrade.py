"""USB UEFI upgrade test. Pass two distinct Wrenway debug stick images, oldest first."""

import hashlib
import json
import os
import shutil
import socket
import sqlite3
import subprocess as sp
import sys
import tempfile
import uuid
from pathlib import Path

import pexpect


def run(*args):
    return sp.check_output(args, text=True)


if not __debug__:
    raise SystemExit("Run without -O so the experiment checks its assertions")
Path("target").mkdir(exist_ok=True)
a, b = [Path(p).resolve(strict=True) for p in sys.argv[1:]]
tools = Path.home() / ".cache/wrenway/tools/mkosi-v26-trixie/usr/bin"
if not shutil.which("mcopy"):
    os.environ["PATH"] += ":" + str(tools)
work = Path(tempfile.mkdtemp(prefix="ab-", dir="target")).resolve()
print(work, flush=True)
os.chdir(work)
firmware = Path("/usr/share/OVMF")
shutil.copy(firmware / "OVMF_VARS_4M.fd", "vars.fd")
mib = 1024**2
disk = Path("box.raw")
with disk.open("xb") as f:
    f.truncate(8192 * mib)
gpt = ["sgdisk", "-o", "-n1:2048:+512M", "-t1:ef00", "-c1:esp"]
hashes = []
for slot, src in enumerate((a, b)):
    esp, usr, verity = [
        line.split()
        for line in run(
            "partx", "-g", "-o", "START,SECTORS,UUID,TYPE", src
        ).splitlines()
    ]
    hashes.append((usr[2] + verity[2]).replace("-", ""))
    for i, (start, count, guid, kind) in enumerate((usr, verity)):
        n = 2 + slot * 2 + i
        offset = 513 + slot * 2112 + i * 2048
        size = (2048, 64)[i]
        assert int(count) * 512 <= size * mib
        gpt.extend(
            [
                f"-n{n}:{offset * 2048}:+{size}M",
                f"-t{n}:{kind}",
                f"-u{n}:{guid if not slot else uuid.uuid4()}",
                f"-c{n}:" + ("_empty" if slot else "wrenway_0.1.0"),
                f"-A{n}:set:60",
            ]
        )
        if slot:
            continue
        run(
            "dd",
            f"if={src}",
            f"of={disk}",
            "bs=1M",
            f"skip={int(start) * 512}B",
            f"count={int(count) * 512}B",
            f"seek={offset}",
            "conv=notrunc",
            "status=none",
        )
    media = f"{src}@@{int(esp[0]) * 512}"

    if not slot:
        run("mcopy", "-i", media, "::/EFI/BOOT/BOOTX64.EFI", "boot.efi")
assert hashes[0] != hashes[1]
run(
    *gpt, "-n6:0:0", "-t6:4d21b016-b534-45c2-a9fb-5c16e091fd2d", "-c6:wrenway-var", disk
)
run("mkfs.ext4", "-q", "-F", "-E", f"offset={4737 * mib}", disk, "1300M")
run("mkfs.vfat", "-F32", "--offset=2048", disk, "524288")
fat = ["-i", "box.raw@@1M"]
run("mmd", *fat, "::/EFI", "::/EFI/BOOT", "::/EFI/Linux", "::/loader")
run("mcopy", *fat, "boot.efi", "::/EFI/BOOT/BOOTX64.EFI")
run("mcopy", "-i", f"{a}@@1M", "::/EFI/Linux/*.efi", ".")
run("mcopy", *fat, next(Path(".").glob("wrenway-*.efi")), "::/EFI/Linux/")
Path("loader.conf").write_text("timeout 0\n")
run("mcopy", *fat, "loader.conf", "::/loader/loader.conf")
machine = str(uuid.uuid4())


def boot(name, trial=False, fail=False, kept=False, usb=False):
    print("Boot:", name, flush=True)
    args = [
        "-machine",
        "q35,accel=kvm",
        "-cpu",
        "host",
        "-m",
        "2048",
        "-smp",
        "2",
        "-uuid",
        machine,
        "-display",
        "none",
        "-monitor",
        "unix:monitor.sock,server=on,wait=off" if usb else "none",
        "-serial",
        "stdio",
        "-nic",
        "none",
        "-device",
        "virtio-net-pci",
        "-device",
        "virtio-net-pci",
        "-drive",
        f"if=pflash,format=raw,readonly=on,file={firmware}/OVMF_CODE_4M.fd",
        "-drive",
        "if=pflash,format=raw,file=vars.fd",
        "-drive",
        "if=none,id=disk,format=raw,file=box.raw",
        "-device",
        "virtio-blk-pci,drive=disk,bootindex=2",
    ]
    if usb:
        shutil.copy(firmware / "OVMF_VARS_4M.fd", "usb-vars.fd")
        args[args.index("if=pflash,format=raw,file=vars.fd")] = (
            "if=pflash,format=raw,file=usb-vars.fd"
        )
        args.extend(
            [
                "-no-reboot",
                "-device",
                "qemu-xhci,id=xhci",
                "-drive",
                f"if=none,id=stick,format=raw,file={b},snapshot=on",
                "-device",
                "usb-storage,bus=xhci.0,drive=stick,id=usb,bootindex=1",
            ]
        )
    with (
        open(name + ".log", "wb") as log,
        pexpect.spawn("qemu-system-x86_64", args, timeout=330) as vm,
    ):
        vm.logfile_read = log

        def prompt(slot):
            vm.expect(rb"root@[^\r\n]*# ")
            vm.sendline(b"cat /proc/cmdline")
            vm.expect_exact(("usrhash=" + hashes[slot]).encode())
            vm.sendline(
                b"sleep 5; systemctl is-active --quiet wrenway-core && echo AB-READY"
            )
            vm.expect(rb"\rAB-READY\r")

        if usb:
            prompt(1)
            vm.sendline(b"curl -ksS https://127.0.0.1/api/v1/system; echo")
            vm.expect_exact(b'"upgradeable":true', timeout=15)
            vm.sendline(
                b"curl -ksS -H 'Wrenway-Anti-Forgery: 1' -H 'Content-Type: application/json' "
                b"""-d '{"disk":"vda"}' https://127.0.0.1/api/v1/system/upgrade; echo"""
            )
            vm.sendline(
                b"for i in {1..90}; do systemctl show -p StatusText wrenway-install; systemctl is-failed --quiet wrenway-install && break; sleep 1; done; journalctl -u wrenway-install --no-pager; echo END-LOG"
            )
            assert (
                vm.expect([b"StatusText=remove_media", rb"\rEND-LOG\r"], timeout=110)
                == 0
            )
            with socket.socket(socket.AF_UNIX) as monitor:
                monitor.connect("monitor.sock")
                monitor.recv(4096)
                monitor.sendall(b"device_del usb\n")
                vm.expect(pexpect.EOF, timeout=30)
            assert hashes[1] + "+1.efi" in run("mdir", *fat, "-b", "::/EFI/Linux")
            return

        prompt(int(trial or kept))
        if kept:
            vm.sendline(
                b"test -s /var/lib/wrenway-b/store.sqlite && ! systemctl is-active --quiet wrenway-trial && echo AB-PERSISTED"
            )
            vm.expect(rb"\rAB-PERSISTED\r")
        if trial:
            vm.sendline(
                b"systemctl status --no-pager wrenway-trial; ls -l /boot/EFI/Linux; ls /var/lib/private"
            )
            vm.expect_exact(b"activating")
            if fail:
                # The management health check now fails while the core still runs.
                vm.sendline(b"mount --bind /usr/bin/false /usr/bin/curl")
                vm.expect_exact(b"reboot: Restarting system")
                prompt(0)
            else:
                vm.sendline(
                    b"until systemctl is-active --quiet wrenway-trial; do sleep 2; done; echo AB-KEPT"
                )
                vm.expect(rb"\rAB-KEPT\r")
        vm.sendline(b"systemctl poweroff")
        vm.expect(pexpect.EOF)
    print(run("mdir", *fat, "::/EFI/Linux"))


def state(name, store="wrenway"):
    run(
        "dd",
        "if=box.raw",
        "of=var.raw",
        "bs=1M",
        "skip=4737",
        "count=1300",
        "conv=sparse",
        "status=none",
    )
    # A clean shutdown should leave no uncheckpointed SQLite transactions.
    listing = run("debugfs", "-R", f"ls -l /lib/private/{store}", "var.raw")
    assert "store.sqlite-wal" not in listing
    Path(name).mkdir()
    run(
        "debugfs",
        "-R",
        f"dump /lib/private/{store}/store.sqlite {name}/store.sqlite",
        "var.raw",
    )
    with sqlite3.connect(f"{name}/store.sqlite") as db:
        assert db.execute("pragma integrity_check").fetchone() == ("ok",)
        (doc,) = db.execute("select document from state where id=1").fetchone()
        print(name, hashlib.sha256(doc.encode()).hexdigest(), flush=True)
        assert json.loads(doc)["lan"] and json.loads(doc)["radius_secret"]
        return doc


boot("baseline")
before = state("before")
boot("usb", usb=True)
boot("failed", True, True)
assert "+0-1.efi" in run("mdir", *fat, "-b", "::/EFI/Linux")
assert before == state("recovered")
boot("retry", usb=True)
boot("healthy", True)
assert hashes[1] + ".efi" in run("mdir", *fat, "-b", "::/EFI/Linux")
assert before == state("kept", "wrenway-b")
boot("confirmed", kept=True)
assert before == state("confirmed-state", "wrenway-b")
print("PASS")
