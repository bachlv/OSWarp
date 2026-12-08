import pytest

from oswarp.firmware import (
    FirmwareEntry,
    FirmwareView,
    attach_disks,
    boot_order_with,
    check_boot_id,
    extract_partuuid,
    firmware_marks,
    format_disk,
    parse_efibootmgr,
    resolve_disk_for_path,
    _classify,
    _hint,
)
from oswarp.gui import _confirm_text, _row_label
from oswarp.config import BOOT_NEXT, BOOT_ORDER

EXPECTED_ORDER = ("0004", "0005", "0001", "0000", "0003", "0002")


class TestParseEfibootmgr:
    def test_order_and_entries_follow_boot_order(self, efibootmgr_verbose):
        view = parse_efibootmgr(efibootmgr_verbose)
        assert view.order == EXPECTED_ORDER
        assert [entry.boot_id for entry in view.entries] == list(EXPECTED_ORDER)

    def test_titles_and_paths(self, efibootmgr_verbose):
        view = parse_efibootmgr(efibootmgr_verbose)
        by_id = {entry.boot_id: entry for entry in view.entries}
        assert by_id["0004"].title == "Windows Boot Manager"
        assert by_id["0004"].path.startswith("HD(1,GPT,9ab9531a-2517-4999-9153-97b4a9634314")
        assert "\\EFI\\Microsoft\\Boot\\bootmgfw.efi" in by_id["0004"].path
        assert by_id["0005"].title == "Fedora"
        assert by_id["0005"].path.endswith("\\EFI\\fedora\\shimaa64.efi")
        assert by_id["0002"].title == "EFI Network"

    def test_all_entries_active(self, efibootmgr_verbose):
        view = parse_efibootmgr(efibootmgr_verbose)
        assert all(entry.active for entry in view.entries)

    def test_hints(self, efibootmgr_verbose):
        view = parse_efibootmgr(efibootmgr_verbose)
        hints = {entry.boot_id: entry.hint for entry in view.entries}
        assert hints["0004"] == "Windows"
        assert hints["0005"] == "Linux"
        assert hints["0000"] == ""
        assert hints["0001"] == ""
        assert hints["0002"] == ""
        assert hints["0003"] == ""

    def test_verbose_dp_and_data_lines_are_ignored(self, efibootmgr_verbose):
        view = parse_efibootmgr(efibootmgr_verbose)
        assert len(view.entries) == 6

    def test_plain_output_matches_verbose_output(self, efibootmgr_verbose, efibootmgr_plain):
        assert parse_efibootmgr(efibootmgr_plain) == parse_efibootmgr(efibootmgr_verbose)

    def test_boot_current_and_unknown_lines_are_ignored(self):
        view = parse_efibootmgr("BootCurrent: 0005\nTimeout: 1 seconds\nBootOrder: 0005\nBoot0005* Fedora\tHD(1)/\\EFI\\fedora\\shimx64.efi\n")
        assert view.order == ("0005",)
        assert len(view.entries) == 1

    def test_boot_next_line_is_ignored(self):
        view = parse_efibootmgr("BootNext: 0004\nBootOrder: 0005\nBoot0005* Fedora\tHD(1)/\\EFI\\fedora\\shimx64.efi\n")
        assert view.order == ("0005",)
        assert [entry.boot_id for entry in view.entries] == ["0005"]

    def test_inactive_entry_without_star(self):
        view = parse_efibootmgr("BootOrder: 0001\nBoot0001  Old Entry\t\\EFI\\old\\grubx64.efi\n")
        assert view.entries[0].active is False
        assert view.entries[0].hint == "Linux"

    def test_entry_without_path(self):
        view = parse_efibootmgr("BootOrder: 0001\nBoot0001* Bare Title\n")
        assert view.entries[0].title == "Bare Title"
        assert view.entries[0].path == ""

    def test_entry_not_in_order_is_dropped_from_entries(self):
        view = parse_efibootmgr("BootOrder: 0001\nBoot0001* One\t\\a\\shimx64.efi\nBoot0002* Two\t\\b\\shimx64.efi\n")
        assert [entry.boot_id for entry in view.entries] == ["0001"]

    def test_duplicate_order_ids_are_deduplicated(self):
        view = parse_efibootmgr("BootOrder: 0001,0001,0002\nBoot0001* One\t\\a\\shimx64.efi\nBoot0002* Two\t\\b\\shimx64.efi\n")
        assert view.order == ("0001", "0002")

    def test_malformed_boot_order_is_dropped(self):
        view = parse_efibootmgr("BootOrder: XYZW\nBoot0001* One\t\\a\\shimx64.efi\n")
        assert view.order == ()
        assert view.entries == ()

    def test_missing_boot_order(self):
        view = parse_efibootmgr("Boot0001* One\t\\a\\shimx64.efi\n")
        assert view.order == ()
        assert view.entries == ()

    def test_empty_text(self):
        view = parse_efibootmgr("")
        assert view.order == ()
        assert view.entries == ()

    def test_windows_entry_with_glued_bcd_blob(self, efibootmgr_verbose):
        # The real Windows entry has raw BCD bytes glued onto bootmgfw.efi;
        # the .efi cut in _loader_file must still recover the loader name.
        view = parse_efibootmgr(efibootmgr_verbose)
        windows = next(entry for entry in view.entries if entry.boot_id == "0004")
        assert windows.path.split("bootmgfw.efi", 1)[1] != ""
        assert windows.hint == "Windows"


class TestFirmwareMarks:
    def test_first_in_order_is_default(self, efibootmgr_verbose):
        view = parse_efibootmgr(efibootmgr_verbose)
        assert firmware_marks("0004", view) == ("DefaultBoot",)
        assert firmware_marks("0005", view) == ()

    def test_empty_order_marks_nothing(self):
        view = parse_efibootmgr("")
        assert firmware_marks("0004", view) == ()


class TestCheckBootId:
    @pytest.mark.parametrize("raw,expected", [
        ("0005", "0005"),
        ("00ab", "00AB"),
        ("ffff", "FFFF"),
    ])
    def test_valid(self, raw, expected):
        assert check_boot_id(raw) == expected

    @pytest.mark.parametrize("raw", ["", None, "000", "00005", "GGGG", "0 05", "-001"])
    def test_invalid(self, raw):
        with pytest.raises(ValueError):
            check_boot_id(raw)


class TestBootOrderWith:
    def test_moves_target_to_front(self):
        assert boot_order_with(EXPECTED_ORDER, "0005") == ("0005", "0004", "0001", "0000", "0003", "0002")

    def test_already_first(self):
        assert boot_order_with(EXPECTED_ORDER, "0004") == EXPECTED_ORDER

    def test_deduplicates(self):
        assert boot_order_with(("0001", "0002", "0001"), "0002") == ("0002", "0001")

    def test_accepts_lowercase(self):
        assert boot_order_with(("0001", "0002"), "000a") == ("000A", "0001", "0002")

    def test_empty_order_raises(self):
        with pytest.raises(ValueError):
            boot_order_with((), "0001")

    def test_invalid_target_raises(self):
        with pytest.raises(ValueError):
            boot_order_with(("0001",), "oops")

    def test_invalid_order_member_raises(self):
        with pytest.raises(ValueError):
            boot_order_with(("0001", "junk"), "0001")


class TestClassify:
    @pytest.mark.parametrize("text", [
        "HD(1,GPT,abc)/\\EFI\\Microsoft\\Boot\\bootmgfw.efi",
        "\\EFI\\MICROSOFT\\BOOT\\BOOTMGFW.EFI",
        "/EFI/Microsoft/Boot/bootmgfw.efi",
        "EFI\\Microsoft\\Boot\\bootmgfw.efi",
        "HD(1)/\\EFI\\some\\bootmgfw.efi",
        "File(\\EFI\\Microsoft\\Boot\\bootmgfw.efi)",
    ])
    def test_windows(self, text):
        assert _classify(text) == "Windows"

    @pytest.mark.parametrize("text", [
        "HD(1)/\\EFI\\fedora\\shimx64.efi",
        "HD(1)/\\EFI\\fedora\\shimaa64.efi",
        "HD(1)/\\EFI\\ubuntu\\grubx64.efi",
        "HD(1)/\\EFI\\systemd\\systemd-bootx64.efi",
        "File(\\efi\\ubuntu\\shimx64.efi)",
        "shimx64.efi extra arguments",
    ])
    def test_linux(self, text):
        assert _classify(text) == "Linux"

    @pytest.mark.parametrize("text", [
        "",
        "HD(1)/\\EFI\\BOOT\\BOOTX64.EFI",
        "PciRoot(0x0)/Pci(0x13,0x0)/Sata(1,0,0)",
        "EFI Network",
        "Windows Boot Manager",
    ])
    def test_unknown(self, text):
        assert _classify(text) == ""

    def test_glued_optional_data_is_cut_after_efi(self):
        # efibootmgr glues optional data (hex) onto the file path without a
        # separator; classification must see the bare loader name anyway.
        assert _classify("\\efi\\fedora\\shimx64.efi57494e") == "Linux"
        assert _classify("\\efi\\boot\\bootmgfw.efi57494e444f") == "Windows"


class TestHint:
    def test_path_wins_over_title(self):
        assert _hint("My Linux", "\\EFI\\Microsoft\\Boot\\bootmgfw.efi") == "Windows"

    def test_falls_back_to_title(self):
        assert _hint("shimx64.efi rescue", "") == "Linux"

    def test_neither(self):
        assert _hint("EFI Network", "PciRoot(0x0)/Sata(1,0,0)") == ""


class TestExtractPartuuid:
    def test_gpt_at_start(self):
        path = "HD(1,GPT,9AB9531A-2517-4999-9153-97B4A9634314,0x800,0x32000)/\\EFI\\fedora\\shimx64.efi"
        assert extract_partuuid(path) == "9ab9531a-2517-4999-9153-97b4a9634314"

    def test_gpt_nested_under_pci_path(self):
        path = "PciRoot(0x0)/Pci(0x1d,0x0)/NVMe(0x1,00-00)/HD(2,GPT,11111111-2222-3333-4444-555555555555,0x800,0x1000)/File(\\EFI\\ubuntu\\grubx64.efi)"
        assert extract_partuuid(path) == "11111111-2222-3333-4444-555555555555"

    def test_mbr_with_0x_prefix(self):
        assert extract_partuuid("HD(1,MBR,0x12345678,0x800,0x32000)/\\EFI\\boot\\bootx64.efi") == "12345678-01"

    def test_mbr_zero_pads_short_signature(self):
        assert extract_partuuid("HD(10,MBR,0xabc,0x800,0x32000)") == "00000abc-0a"

    def test_non_partition_paths_return_empty(self):
        assert extract_partuuid("PciRoot(0x0)/Pci(0x13,0x0)/Sata(1,0,0)") == ""
        assert extract_partuuid("") == ""


class TestFormatDisk:
    def test_name_and_model(self):
        assert format_disk("nvme0n1", "Samsung SSD 980 PRO 1TB") == "nvme0n1: Samsung SSD 980 PRO 1TB"

    def test_collapses_whitespace_in_model(self):
        assert format_disk("sda", "  CT1000MX500SSD1   \n") == "sda: CT1000MX500SSD1"

    def test_name_only_when_model_empty(self):
        assert format_disk("vda", "") == "vda"
        assert format_disk("vda", "   ") == "vda"


class TestResolveDiskForPath:
    def test_nvme_partition_via_sysfs(self, tmp_path):
        dev_dir = tmp_path / "dev"
        part_dev = dev_dir / "nvme0n1p1"
        by_partuuid = dev_dir / "disk" / "by-partuuid"
        sys_devices_disk = tmp_path / "sys" / "devices" / "nvme0" / "nvme0n1"
        sys_devices_part = sys_devices_disk / "nvme0n1p1"
        sys_class_block = tmp_path / "sys" / "class" / "block"
        sys_block = tmp_path / "sys" / "block"

        dev_dir.mkdir(parents=True)
        part_dev.write_text("", encoding="utf-8")
        by_partuuid.mkdir(parents=True)
        (by_partuuid / "9ab9531a-2517-4999-9153-97b4a9634314").symlink_to(part_dev)

        (sys_devices_disk / "device").mkdir(parents=True)
        (sys_devices_disk / "device" / "model").write_text("Samsung SSD 980 PRO 1TB\n", encoding="utf-8")
        sys_devices_part.mkdir(parents=True)
        (sys_devices_part / "partition").write_text("1\n", encoding="utf-8")
        sys_class_block.mkdir(parents=True)
        (sys_class_block / "nvme0n1p1").symlink_to(sys_devices_part)
        sys_block.mkdir(parents=True)

        path = "HD(1,GPT,9ab9531a-2517-4999-9153-97b4a9634314,0x800,0x32000)/\\EFI\\fedora\\shimx64.efi"
        got = resolve_disk_for_path(
            path,
            by_partuuid_dir=by_partuuid,
            sys_class_block_dir=sys_class_block,
            sys_block_dir=sys_block,
        )
        assert got == "nvme0n1: Samsung SSD 980 PRO 1TB"

    def test_sata_partition_without_model_falls_back_to_disk_name(self, tmp_path):
        dev_dir = tmp_path / "dev"
        part_dev = dev_dir / "vda1"
        by_partuuid = dev_dir / "disk" / "by-partuuid"
        sys_devices_disk = tmp_path / "sys" / "devices" / "virtio0" / "block" / "vda"
        sys_devices_part = sys_devices_disk / "vda1"
        sys_class_block = tmp_path / "sys" / "class" / "block"
        sys_block = tmp_path / "sys" / "block"

        dev_dir.mkdir(parents=True)
        part_dev.write_text("", encoding="utf-8")
        by_partuuid.mkdir(parents=True)
        (by_partuuid / "12345678-01").symlink_to(part_dev)

        sys_devices_part.mkdir(parents=True)
        (sys_devices_part / "partition").write_text("1\n", encoding="utf-8")
        sys_class_block.mkdir(parents=True)
        (sys_class_block / "vda1").symlink_to(sys_devices_part)
        sys_block.mkdir(parents=True)

        got = resolve_disk_for_path(
            "HD(1,MBR,0x12345678,0x800,0x32000)/\\EFI\\boot\\bootx64.efi",
            by_partuuid_dir=by_partuuid,
            sys_class_block_dir=sys_class_block,
            sys_block_dir=sys_block,
        )
        assert got == "vda"

    def test_falls_back_to_device_name_when_sysfs_absent(self, tmp_path):
        dev_dir = tmp_path / "dev"
        part_dev = dev_dir / "sda2"
        by_partuuid = dev_dir / "disk" / "by-partuuid"

        dev_dir.mkdir(parents=True)
        part_dev.write_text("", encoding="utf-8")
        by_partuuid.mkdir(parents=True)
        (by_partuuid / "9ab9531a-2517-4999-9153-97b4a9634314").symlink_to(part_dev)

        got = resolve_disk_for_path(
            "HD(2,GPT,9ab9531a-2517-4999-9153-97b4a9634314,0x800,0x32000)/\\EFI\\ubuntu\\grubx64.efi",
            by_partuuid_dir=by_partuuid,
            sys_class_block_dir=tmp_path / "missing-class",
            sys_block_dir=tmp_path / "missing-block",
        )
        assert got == "sda"

    def test_unknown_partuuid_returns_empty(self, tmp_path):
        got = resolve_disk_for_path(
            "HD(1,GPT,9ab9531a-2517-4999-9153-97b4a9634314,0x800,0x32000)/\\EFI\\fedora\\shimx64.efi",
            by_partuuid_dir=tmp_path / "empty",
            sys_class_block_dir=tmp_path / "empty",
            sys_block_dir=tmp_path / "empty",
        )
        assert got == ""


class TestAttachDisks:
    def test_caches_per_partuuid_and_attaches_disk(self, efibootmgr_verbose):
        view = parse_efibootmgr(efibootmgr_verbose)
        calls = []

        def resolver(path: str) -> str:
            calls.append(path)
            if "9ab9531a-2517-4999-9153-97b4a9634314" in path:
                return "nvme0n1: VMware Virtual NVMe Disk"
            return ""

        enriched = attach_disks(view, resolver=resolver)
        by_id = {entry.boot_id: entry for entry in enriched.entries}
        assert by_id["0004"].disk == "nvme0n1: VMware Virtual NVMe Disk"
        assert by_id["0005"].disk == "nvme0n1: VMware Virtual NVMe Disk"
        assert by_id["0002"].disk == ""
        # Entries 0004 and 0005 share the same GPT PARTUUID, so resolver runs once for that ESP.
        assert sum(1 for p in calls if "9ab9531a-2517-4999-9153-97b4a9634314" in p) == 1


class TestGuiDiskDisplay:
    def test_row_label_includes_disk_when_present(self):
        entry = FirmwareEntry(
            boot_id="0004",
            title="Windows Boot Manager",
            path="",
            active=True,
            hint="Windows",
            disk="nvme0n1: Samsung SSD 980 PRO",
        )
        view = FirmwareView(order=("0004", "0005"), entries=(entry,))
        assert _row_label(entry, view) == "Windows Boot Manager 〔DefaultBoot〕 · nvme0n1: Samsung SSD 980 PRO · Boot0004"

    def test_row_label_omits_disk_when_empty(self):
        entry = FirmwareEntry(
            boot_id="0002",
            title="EFI Network",
            path="",
            active=False,
            hint="",
            disk="",
        )
        view = FirmwareView(order=("0004", "0002"), entries=(entry,))
        assert _row_label(entry, view) == "EFI Network · Boot0002 · Inactive"

    def test_confirm_text_includes_disk(self):
        entry = FirmwareEntry(
            boot_id="0004",
            title="Windows Boot Manager",
            path="",
            active=True,
            hint="Windows",
            disk="nvme0n1: Samsung SSD 980 PRO",
        )
        assert _confirm_text(entry, "", BOOT_NEXT) == (
            "Reboot to Windows Boot Manager?\n"
            "nvme0n1: Samsung SSD 980 PRO\n"
            "\n"
            "This will change only the next boot."
        )

    def test_confirm_text_without_disk_or_on_error(self):
        entry = FirmwareEntry(
            boot_id="0002",
            title="EFI Network",
            path="",
            active=True,
            hint="",
            disk="",
        )
        assert _confirm_text(entry, "", BOOT_ORDER) == (
            "Reboot to EFI Network?\n"
            "\n"
            "This will change the default boot order."
        )
        with_disk = FirmwareEntry(
            boot_id="0004",
            title="Windows Boot Manager",
            path="",
            active=True,
            hint="Windows",
            disk="nvme0n1: Samsung SSD 980 PRO",
        )
        assert _confirm_text(with_disk, "Could not set BootNext.", BOOT_NEXT) == (
            "Could not set BootNext.\n"
            "\n"
            "This will change only the next boot."
        )
