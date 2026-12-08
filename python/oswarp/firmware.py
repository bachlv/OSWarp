"""Read firmware boot entries. Parses efibootmgr output."""

from __future__ import annotations

import os
import re
from dataclasses import dataclass, replace
from pathlib import Path
from typing import Callable

_ENTRY = re.compile(r"^Boot([0-9A-Fa-f]{4})(\*?)\s+(.*)$")
_GPT_HD = re.compile(
    r"HD\(\s*\d+\s*,\s*GPT\s*,\s*([0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12})\s*,",
    re.IGNORECASE,
)
_MBR_HD = re.compile(
    r"HD\(\s*(\d+)\s*,\s*MBR\s*,\s*(?:0x)?([0-9A-Fa-f]{1,8})\s*,",
    re.IGNORECASE,
)
_DEFAULT_BY_PARTUUID = Path("/dev/disk/by-partuuid")
_DEFAULT_SYS_CLASS_BLOCK = Path("/sys/class/block")
_DEFAULT_SYS_BLOCK = Path("/sys/block")


@dataclass(frozen=True)
class FirmwareEntry:
    boot_id: str
    title: str
    path: str
    active: bool
    hint: str
    disk: str = ""


@dataclass(frozen=True)
class FirmwareView:
    order: tuple[str, ...]
    entries: tuple[FirmwareEntry, ...]


def firmware_marks(boot_id: str, view: FirmwareView) -> tuple[str, ...]:
    if view.order and boot_id == view.order[0]:
        return ("DefaultBoot",)
    return ()


def parse_efibootmgr(text: str) -> FirmwareView:
    order: list[str] = []
    found: dict[str, FirmwareEntry] = {}
    for raw in text.splitlines():
        line = raw.rstrip()
        if line.startswith("BootOrder:"):
            try:
                order = _parse_order(line.split(":", 1)[1])
            except ValueError:
                order = []
            continue
        match = _ENTRY.match(line)
        if match is None:
            continue
        boot_id, star, rest = match.group(1).upper(), match.group(2), match.group(3)
        title, path = _split_title(rest)
        found[boot_id] = FirmwareEntry(
            boot_id=boot_id,
            title=title,
            path=path,
            active=star == "*",
            hint=_hint(title, path),
        )
    entries = [found[boot_id] for boot_id in order if boot_id in found]
    return FirmwareView(
        order=tuple(order),
        entries=tuple(entries),
    )


def boot_order_with(order: tuple[str, ...], boot_id: str) -> tuple[str, ...]:
    """Move boot_id to the front and keep every previous entry."""
    boot_id = check_boot_id(boot_id)
    if not order:
        raise ValueError("empty")
    cleaned: list[str] = []
    for item in order:
        item = check_boot_id(item)
        if item not in cleaned:
            cleaned.append(item)
    rest = [item for item in cleaned if item != boot_id]
    return (boot_id, *rest)


def check_boot_id(boot_id: str) -> str:
    if not re.fullmatch(r"[0-9A-Fa-f]{4}", boot_id or ""):
        raise ValueError(boot_id)
    return boot_id.upper()


def _parse_order(text: str) -> list[str]:
    order: list[str] = []
    for part in text.split(","):
        part = part.strip().upper()
        if not part:
            continue
        if not re.fullmatch(r"[0-9A-F]{4}", part):
            raise ValueError(part)
        if part not in order:
            order.append(part)
    return order


def _split_title(rest: str) -> tuple[str, str]:
    if "\t" in rest:
        title, path = rest.split("\t", 1)
        return title.strip(), path.strip()
    return rest.strip(), ""


def _hint(title: str, path: str) -> str:
    """Classify by the loader path.."""
    found = _classify(path)
    if found:
        return found
    return _classify(title)


def _classify(text: str) -> str:
    if not text:
        return ""
    folded = text.replace("/", "\\").lower()
    if "\\efi\\microsoft\\" in folded or folded.startswith("efi\\microsoft\\"):
        return "Windows"
    file_name = _loader_file(folded)
    if file_name == "bootmgfw.efi":
        return "Windows"
    if not file_name.endswith(".efi"):
        return ""
    if file_name.startswith(("shim", "grub", "systemd-boot")):
        return "Linux"
    return ""


def _loader_file(folded: str) -> str:
    match = re.search(r"file\(([^)]*)\)", folded)
    target = match.group(1) if match else folded
    file_name = target.rsplit("\\", 1)[-1]
    file_name = file_name.split(" ", 1)[0]
    # efibootmgr glues optional data (hex) right onto the file path without a separator.
    marker = file_name.find(".efi")
    if marker >= 0:
        file_name = file_name[:marker + 4]
    return file_name


def extract_partuuid(path: str) -> str:
    """Extract the normalized Linux PARTUUID from an efibootmgr HD(...) node."""
    if not path:
        return ""
    gpt = _GPT_HD.search(path)
    if gpt is not None:
        return gpt.group(1).lower()
    mbr = _MBR_HD.search(path)
    if mbr is not None:
        part_num = int(mbr.group(1))
        sig = int(mbr.group(2), 16)
        if part_num > 0 and sig > 0:
            return f"{sig:08x}-{part_num:02x}"
    return ""


def format_disk(disk_name: str, model: str = "") -> str:
    name = (disk_name or "").strip()
    cleaned_model = " ".join((model or "").split())
    if not name:
        return cleaned_model
    if cleaned_model:
        return f"{name}: {cleaned_model}"
    return name


def resolve_disk_for_path(
    path: str,
    *,
    by_partuuid_dir: Path = _DEFAULT_BY_PARTUUID,
    sys_class_block_dir: Path = _DEFAULT_SYS_CLASS_BLOCK,
    sys_block_dir: Path = _DEFAULT_SYS_BLOCK,
) -> str:
    """Resolve an efibootmgr device path to its container disk label and model."""
    partuuid = extract_partuuid(path)
    if not partuuid:
        return ""
    link = _find_partuuid_link(by_partuuid_dir, partuuid)
    if link is None:
        return ""
    try:
        resolved_dev = os.path.realpath(link)
    except OSError:
        return ""
    dev_name = Path(resolved_dev).name
    if not dev_name:
        return ""
    disk_name, disk_dir = _container_disk(dev_name, sys_class_block_dir)
    if not disk_name:
        return ""
    model = _read_disk_model(disk_name, disk_dir, sys_block_dir)
    return format_disk(disk_name, model)


def attach_disks(
    view: FirmwareView,
    resolver: Callable[[str], str] = resolve_disk_for_path,
) -> FirmwareView:
    """Return a FirmwareView with container disk labels attached to each entry."""
    cache: dict[str, str] = {}
    updated: list[FirmwareEntry] = []
    for entry in view.entries:
        key = extract_partuuid(entry.path) or entry.path
        if key not in cache:
            try:
                cache[key] = resolver(entry.path) or ""
            except Exception:
                cache[key] = ""
        disk = cache[key]
        if disk == entry.disk:
            updated.append(entry)
        else:
            updated.append(replace(entry, disk=disk))
    return FirmwareView(order=view.order, entries=tuple(updated))


def _find_partuuid_link(by_partuuid_dir: Path, partuuid: str) -> Path | None:
    direct = by_partuuid_dir / partuuid
    if direct.exists():
        return direct
    try:
        for candidate in by_partuuid_dir.iterdir():
            if candidate.name.lower() == partuuid:
                return candidate
    except OSError:
        return None
    return None


def _container_disk(dev_name: str, sys_class_block_dir: Path) -> tuple[str, Path | None]:
    sys_entry = sys_class_block_dir / dev_name
    if sys_entry.exists():
        try:
            real_sys = Path(os.path.realpath(sys_entry))
            if (real_sys / "partition").exists():
                return real_sys.parent.name, real_sys.parent
            return real_sys.name, real_sys
        except OSError:
            pass
    return _parent_disk_from_name(dev_name), None


def _parent_disk_from_name(dev_name: str) -> str:
    numbered = re.match(r"^((?:nvme\d+n\d+|mmcblk\d+|loop\d+|md\d+))p\d+$", dev_name)
    if numbered is not None:
        return numbered.group(1)
    simple = re.match(r"^([a-zA-Z]+)\d+$", dev_name)
    if simple is not None:
        return simple.group(1)
    return dev_name


def _read_disk_model(disk_name: str, disk_dir: Path | None, sys_block_dir: Path) -> str:
    candidates: list[Path] = []
    if disk_dir is not None:
        candidates.append(disk_dir / "device" / "model")
    candidates.append(sys_block_dir / disk_name / "device" / "model")
    for model_path in candidates:
        try:
            text = model_path.read_text(encoding="utf-8", errors="replace").strip()
            if text:
                return text
        except OSError:
            continue
    return ""
