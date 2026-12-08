using System;
using System.Drawing;
using System.Windows.Forms;

namespace OSWarp
{
    static class Program
    {
        public const string MethodLabel = "Boot method…";
        public const string EntryLabel = "Boot entry…";
        public const string SetupLabel = "Firmware setup…";
        const int MaxCommandLinkEntries = 8;

        [STAThread]
        static void Main()
        {
            Application.EnableVisualStyles();
            Application.SetCompatibleTextRenderingDefault(false);
            Run();
        }

        static void Run()
        {
            ConfigSettings settings = Config.Load();
            // Set boot method.
            if (settings.Boot.Length == 0)
            {
                string chosen = Prompt.AskBoot(IntPtr.Zero, settings.Boot);
                if (chosen == null)
                    return;
                try
                {
                    Config.Save(chosen, settings.SavedId);
                }
                catch (Exception ex)
                {
                    Prompt.Alert("The settings file could not be written.\n" + Config.ConfigPath() + "\n" + ex.Message);
                    return;
                }
                settings.Boot = chosen;
            }
            Boot.Mode = settings.Boot;

            // Set entries.
            string error = Boot.Load();
            if (error != null)
            {
                Prompt.Alert(error);
                return;
            }
            FirmwareEntry target = Config.Resolve(Boot.Entries, settings.SavedId, "Linux");
            if (target == null)
            {
                target = PickEntry(false);
                if (target == null)
                    return;
            }

            while (true)
            {
                int choice = Prompt.Ask(
                    "Reboot to " + target.Title + "?",
                    Firmware.FormatRebootContent(target, Effect()));
                if (choice == Prompt.Config)
                {
                    int action = AskConfig();
                    if (action < 0)
                        continue; // Config canceled.
                    if (action == 0)
                    {
                        string chosen = Prompt.AskBoot(IntPtr.Zero, Boot.Mode);
                        if (chosen == null)
                            continue;
                        ChangeMode(chosen);
                        continue;
                    }
                    if (action == 2)
                    {
                        if (Prompt.Confirm("Reboot into the firmware setup?") && RebootToFirmwareSetup())
                            return;
                        continue;
                    }
                    FirmwareEntry picked = PickEntry(true);
                    if (picked != null)
                        target = picked;
                    continue;
                }
                if (choice != Prompt.Reboot)
                    return;
                if (Boot.Mode == "bootorder" && (Boot.Order.Count == 0 || !Boot.OrderComplete))
                {
                    Prompt.Alert("Could not read the full boot order. Nothing was changed.");
                    continue;
                }
                string failure = Boot.Commit(target);
                if (failure == null)
                    return;
                Prompt.Alert(failure);
            }
        }

        public static int AskConfig()
        {
            return Prompt.AskCommandLinks(
                "What do you want to change?",
                null,
                new string[]
                {
                    MethodLabel + "\nNext boot only or permanent boot order",
                    EntryLabel + "\nChoose which operating system to boot",
                    SetupLabel + "\nReboot directly into UEFI / BIOS settings",
                });
        }

        static bool RebootToFirmwareSetup()
        {
            try
            {
                Firmware.RequestFirmwareSetup();
            }
            catch (Exception ex)
            {
                Prompt.Alert("Could not request the firmware setup.\n" + ex.Message);
                return false;
            }
            try
            {
                Actions.Reboot();
                return true;
            }
            catch (Exception ex)
            {
                Prompt.Alert("The firmware setup was requested, but the reboot did not happen.\n" + ex.Message);
                return false;
            }
        }

        static FirmwareEntry PickEntry(bool canReturn)
        {
            string cancelText = canReturn ? "Back" : "Quit";
            while (true)
            {
                int picked;
                if (Boot.Entries.Count <= MaxCommandLinkEntries)
                {
                    picked = Prompt.AskCommandLinks(
                        "Choose the correct boot entry.",
                        BootModeHint(),
                        CommandLinkRows());
                }
                else
                {
                    picked = ListForm.Ask(
                        ListIntro(),
                        EntryRows(),
                        cancelText,
                        new Size(900, 780),
                        new Size(720, 560));
                }
                if (picked < 0)
                    return null; // Canceled.
                if (RememberEntry(Boot.Entries[picked]))
                    return Boot.Entries[picked];
            }
        }

        static bool RememberEntry(FirmwareEntry entry)
        {
            try
            {
                Config.Save(Boot.Mode, entry.Id);
                return true;
            }
            catch (Exception ex)
            {
                Prompt.Alert(
                    "The settings file could not be written.\n" + Config.ConfigPath() + "\n" + ex.Message);
                return false;
            }
        }

        public static string Effect()
        {
            if (Boot.Mode == "bootnext")
                return "This will change only the next boot.";
            return "This will change the default boot order.";
        }

        static string BootModeHint()
        {
            return Boot.Mode == "bootnext" ? "Next boot only" : "Permanent boot order";
        }

        static string ListIntro()
        {
            return "Choose the correct boot entry. (" + BootModeHint() + ")";
        }

        static string[] CommandLinkRows()
        {
            string defaultId = Boot.Order.Count > 0 ? Boot.Order[0] : "";
            string[] rows = new string[Boot.Entries.Count];
            for (int i = 0; i < Boot.Entries.Count; i++)
                rows[i] = Firmware.FormatCommandLink(Boot.Entries[i], defaultId);
            return rows;
        }

        static string[] EntryRows()
        {
            string defaultId = Boot.Order.Count > 0 ? Boot.Order[0] : "";
            string[] rows = new string[Boot.Entries.Count];
            for (int i = 0; i < Boot.Entries.Count; i++)
                rows[i] = RowLabel(Boot.Entries[i], defaultId);
            return rows;
        }

        static string RowLabel(FirmwareEntry entry, string defaultId)
        {
            return Firmware.FormatEntryLabel(entry, defaultId);
        }

        static void ChangeMode(string mode)
        {
            try
            {
                Config.Save(mode, Config.Load().SavedId);
            }
            catch (Exception ex)
            {
                Prompt.Alert("The settings file could not be written.\n" + Config.ConfigPath() + "\n" + ex.Message);
                return;
            }
            Boot.Mode = mode;
        }
    }
}
