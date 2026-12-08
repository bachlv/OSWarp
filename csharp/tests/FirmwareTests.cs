using System;
using System.IO;
using System.Text;

namespace OSWarp.Tests
{
    // Pure logic in Firmware.cs: id validation, order rewrite, entry
    // classification, and bcdedit output decoding from synthetic bytes.
    static class FirmwareTests
    {
        const string G1 = "{9dea862c-5cdd-4e70-acc1-f32b344d4795}";
        const string G2 = "{a5a30fa2-3d06-4e9f-b5f4-a01df9d1fcba}";
        const string G3 = "{1a5bfe4a-d959-11db-a875-e38d55d89593}";

        public static void Run()
        {
            ValidId();
            OrderWith();
            Classify();
            DecodeOutput();
            DiskFormattingAndLabels();
            DiskIndexResolution();
            DevicePathHelpers();
        }

        static void ValidId()
        {
            T.Check("ValidId: {bootmgr}", Firmware.ValidId("{bootmgr}"));
            T.Check("ValidId: {BOOTMGR} upper", Firmware.ValidId("{BOOTMGR}"));
            T.Check("ValidId: guid", Firmware.ValidId(G1));
            T.Check("ValidId: upper guid", Firmware.ValidId(G1.ToUpperInvariant()));
            T.Check("ValidId: null rejected", !Firmware.ValidId(null));
            T.Check("ValidId: empty rejected", !Firmware.ValidId(""));
            T.Check("ValidId: bare text rejected", !Firmware.ValidId("bootmgr"));
            T.Check("ValidId: missing braces rejected", !Firmware.ValidId("9dea862c-5cdd-4e70-acc1-f32b344d4795"));
            T.Check("ValidId: short guid rejected", !Firmware.ValidId("{9dea862c-5cdd-4e70-acc1-f32b344d479}"));
            T.Check("ValidId: non-hex rejected", !Firmware.ValidId("{9dea862c-5cdd-4e70-acc1-f32b344d479z}"));
        }

        static void OrderWith()
        {
            var order = new[] { G1, G2, G3 };
            T.Eq("OrderWith: moves to front",
                G2 + " " + G1 + " " + G3,
                string.Join(" ", Firmware.OrderWith(order, G2)));
            T.Eq("OrderWith: already first",
                G1 + " " + G2 + " " + G3,
                string.Join(" ", Firmware.OrderWith(order, G1)));
            T.Eq("OrderWith: dedupes case-insensitively",
                G3 + " " + G1,
                string.Join(" ", Firmware.OrderWith(new[] { G1, G1.ToUpperInvariant() }, G3)));
            T.Throws<InvalidDataException>("OrderWith: invalid selected",
                delegate { Firmware.OrderWith(order, "not-an-id"); });
            T.Throws<InvalidDataException>("OrderWith: empty order",
                delegate { Firmware.OrderWith(new string[0], G1); });
            T.Throws<InvalidDataException>("OrderWith: null order",
                delegate { Firmware.OrderWith(null, G1); });
            T.Throws<InvalidDataException>("OrderWith: invalid member",
                delegate { Firmware.OrderWith(new[] { G1, "junk" }, G1); });
        }

        static void Classify()
        {
            T.Eq("Hint: windows dir", "Windows", Firmware.Hint("", "\\EFI\\Microsoft\\Boot\\bootmgfw.efi"));
            T.Eq("Hint: windows dir upper", "Windows", Firmware.Hint("", "\\EFI\\MICROSOFT\\BOOT\\BOOTMGFW.EFI"));
            T.Eq("Hint: windows forward slashes", "Windows", Firmware.Hint("", "/EFI/Microsoft/Boot/bootmgfw.efi"));
            T.Eq("Hint: windows loader name", "Windows", Firmware.Hint("", "\\EFI\\some\\bootmgfw.efi"));
            T.Eq("Hint: linux shim", "Linux", Firmware.Hint("", "\\EFI\\fedora\\shimx64.efi"));
            T.Eq("Hint: linux shim arm64", "Linux", Firmware.Hint("", "\\EFI\\fedora\\shimaa64.efi"));
            T.Eq("Hint: linux grub", "Linux", Firmware.Hint("", "\\EFI\\ubuntu\\grubx64.efi"));
            T.Eq("Hint: linux systemd-boot", "Linux", Firmware.Hint("", "\\EFI\\systemd\\systemd-bootx64.efi"));
            T.Eq("Hint: fallback loader unknown", "", Firmware.Hint("", "\\EFI\\BOOT\\BOOTX64.EFI"));
            T.Eq("Hint: path wins over title", "Windows", Firmware.Hint("My Linux", "\\EFI\\Microsoft\\Boot\\bootmgfw.efi"));
            T.Eq("Hint: title fallback", "Linux", Firmware.Hint("shimx64.efi rescue", ""));
            T.Eq("Hint: nothing known", "", Firmware.Hint("EFI Network", ""));
            T.Eq("Hint: empty", "", Firmware.Hint("", ""));
        }

        static void DecodeOutput()
        {
            T.Eq("DecodeOutput: null", "", Firmware.DecodeOutput(null));
            T.Eq("DecodeOutput: empty", "", Firmware.DecodeOutput(new byte[0]));

            const string text = "The boot order was updated.";
            byte[] body = Encoding.Unicode.GetBytes(text);
            var withBom = new byte[body.Length + 2];
            withBom[0] = 0xFF;
            withBom[1] = 0xFE;
            Array.Copy(body, 0, withBom, 2, body.Length);
            T.Eq("DecodeOutput: utf16le with bom", text, Firmware.DecodeOutput(withBom));

            byte[] noBom = Encoding.Unicode.GetBytes("order1234");
            T.Eq("DecodeOutput: utf16le without bom", "order1234", Firmware.DecodeOutput(noBom));

            byte[] ascii = Encoding.ASCII.GetBytes(text);
            T.Eq("DecodeOutput: ascii", text, Firmware.DecodeOutput(ascii));

            // A dump from another locale replays anywhere once its code page
            // is passed in. These bytes are GBK (code page 936).
            byte[] gbk = new byte[] { 0xB2, 0xE2, 0xCA, 0xD4 };
            T.Eq("DecodeOutput: ansi dump with explicit code page",
                "\u6D4B\u8BD5", Firmware.DecodeOutput(gbk, Encoding.GetEncoding(936)));
        }

        static void DiskFormattingAndLabels()
        {
            T.Eq("FormatDisk: number and model",
                "Disk 0: Samsung SSD 980 PRO 1TB",
                Firmware.FormatDisk(0, "Samsung SSD 980 PRO 1TB"));
            T.Eq("FormatDisk: trims and collapses model whitespace",
                "Disk 1: WD Black SN850X",
                Firmware.FormatDisk(1, "  WD   Black\tSN850X  "));
            T.Eq("FormatDisk: number without model",
                "Disk 2",
                Firmware.FormatDisk(2, ""));
            T.Eq("FormatDisk: number with whitespace model",
                "Disk 0",
                Firmware.FormatDisk(0, "   "));
            T.Eq("FormatDisk: negative number falls back to model",
                "NVMe Drive",
                Firmware.FormatDisk(-1, "NVMe Drive"));

            var withDisk = new FirmwareEntry();
            withDisk.Id = G1;
            withDisk.Title = "Windows Boot Manager";
            withDisk.Disk = "Disk 0: Samsung SSD 980 PRO";
            T.Eq("FormatEntryLabel: default with disk",
                "Windows Boot Manager \u3014DefaultBoot\u3015 \u00B7 Disk 0: Samsung SSD 980 PRO \u00B7 " + G1,
                Firmware.FormatEntryLabel(withDisk, G1.ToUpperInvariant()));
            T.Eq("FormatEntryLabel: non-default with disk",
                "Windows Boot Manager \u00B7 Disk 0: Samsung SSD 980 PRO \u00B7 " + G1,
                Firmware.FormatEntryLabel(withDisk, G2));

            var withoutDisk = new FirmwareEntry();
            withoutDisk.Id = G2;
            withoutDisk.Title = "EFI Network";
            T.Eq("FormatEntryLabel: without disk",
                "EFI Network \u00B7 " + G2,
                Firmware.FormatEntryLabel(withoutDisk, G1));

            T.Eq("FormatRebootContent: with disk",
                "Disk 0: Samsung SSD 980 PRO\n\nThis will change only the next boot.",
                Firmware.FormatRebootContent(withDisk, "This will change only the next boot."));
            T.Eq("FormatRebootContent: without disk",
                "This will change the default boot order.",
                Firmware.FormatRebootContent(withoutDisk, "This will change the default boot order."));

            T.Eq("FormatCommandLink: default with disk",
                "Windows Boot Manager \u3014DefaultBoot\u3015\nDisk 0: Samsung SSD 980 PRO \u00B7 " + G1,
                Firmware.FormatCommandLink(withDisk, G1.ToUpperInvariant()));
            T.Eq("FormatCommandLink: without disk",
                "EFI Network\n" + G2,
                Firmware.FormatCommandLink(withoutDisk, G1));

            var ampersand = new FirmwareEntry();
            ampersand.Id = G3;
            ampersand.Title = "OS & Recovery\nLoader";
            ampersand.Disk = "Disk 1: A&B SSD";
            T.Eq("FormatCommandLink: escapes ampersands and collapses newlines",
                "OS && Recovery Loader\nDisk 1: A&&B SSD \u00B7 " + G3,
                Firmware.FormatCommandLink(ampersand, G1));
        }

        static void DiskIndexResolution()
        {
            var index = new Firmware.DiskIndex();
            index.AddDisk(0, "Samsung SSD 980 PRO 1TB", "{11111111-2222-3333-4444-555555555555}", 0);
            index.AddPartition(0, "{9ab9531a-2517-4999-9153-97b4a9634314}");
            index.AddDisk(1, "", "{aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee}", 0x12345678);
            // Secondary source (e.g. Win32_DiskDrive) fills in a missing model but does not overwrite an existing one.
            index.AddDisk(0, "Generic Disk", null, 0);
            index.AddDisk(1, "WD Black SN850X", null, 0);
            index.AddDisk(2, "", null, 0x00ABCDEF);

            T.Eq("DiskIndex: GPT by partition guid",
                "Disk 0: Samsung SSD 980 PRO 1TB",
                index.ResolveQualified(1, "", "9AB9531A-2517-4999-9153-97B4A9634314"));
            T.Eq("DiskIndex: GPT by disk guid fallback",
                "Disk 1: WD Black SN850X",
                index.ResolveQualified(1, "{AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE}", "{00000000-0000-0000-0000-000000000000}"));
            T.Eq("DiskIndex: MBR by decimal signature",
                "Disk 1: WD Black SN850X",
                index.ResolveQualified(0, "305419896", "1048576"));
            T.Eq("DiskIndex: MBR by hex signature without model",
                "Disk 2",
                index.ResolveQualified(0, "0x00abcdef", "1048576"));
            T.Eq("DiskIndex: unknown GPT returns empty",
                "",
                index.ResolveQualified(1, "{ffffffff-ffff-ffff-ffff-ffffffffffff}", "{ffffffff-ffff-ffff-ffff-ffffffffffff}"));
            T.Eq("DiskIndex: unindexed number formats Disk N",
                "Disk 3",
                index.FormatNumber(3));
        }

        static void DevicePathHelpers()
        {
            T.Eq("ToWin32DevicePath: NT device volume",
                "\\\\.\\GLOBALROOT\\Device\\HarddiskVolume1",
                Firmware.ToWin32DevicePath("\\Device\\HarddiskVolume1"));
            T.Eq("ToWin32DevicePath: trims trailing backslash",
                "\\\\.\\GLOBALROOT\\Device\\HarddiskVolume2",
                Firmware.ToWin32DevicePath("\\Device\\HarddiskVolume2\\"));
            T.Eq("ToWin32DevicePath: drive letter",
                "\\\\.\\C:",
                Firmware.ToWin32DevicePath("C:\\"));
            T.Eq("ToWin32DevicePath: volume guid path",
                "\\\\?\\Volume{9ab9531a-2517-4999-9153-97b4a9634314}",
                Firmware.ToWin32DevicePath("\\\\?\\Volume{9ab9531a-2517-4999-9153-97b4a9634314}\\"));
            T.Eq("ToWin32DevicePath: empty",
                "",
                Firmware.ToWin32DevicePath(""));

            T.Eq("ParseHarddiskNumber: Harddisk0\\Partition1",
                0,
                Firmware.ParseHarddiskNumber("\\Device\\Harddisk0\\Partition1"));
            T.Eq("ParseHarddiskNumber: Harddisk12",
                12,
                Firmware.ParseHarddiskNumber("\\Device\\Harddisk12"));
            T.Eq("ParseHarddiskNumber: HarddiskVolume1 does not match",
                -1,
                Firmware.ParseHarddiskNumber("\\Device\\HarddiskVolume1"));
        }
    }
}
