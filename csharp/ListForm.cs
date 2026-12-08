using System;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Windows.Forms;

namespace OSWarp
{
    sealed class ListRow
    {
        public string Title = "";
        public string Badge = "";
        public string Detail = "";
        public string Subtle = "";

        public bool HasSecondLine
        {
            get { return !string.IsNullOrEmpty(Detail) || !string.IsNullOrEmpty(Subtle); }
        }
    }

    sealed class ListForm : Form
    {
        const TextFormatFlags MeasureFlags =
            TextFormatFlags.SingleLine | TextFormatFlags.NoPrefix | TextFormatFlags.NoPadding;
        const TextFormatFlags DrawFlags =
            TextFormatFlags.SingleLine | TextFormatFlags.NoPrefix | TextFormatFlags.NoPadding
            | TextFormatFlags.EndEllipsis | TextFormatFlags.VerticalCenter;

        readonly Label info = new Label();
        readonly Panel listFrame = new Panel();
        readonly ListBox list = new ListBox();
        readonly FlowLayoutPanel buttons = new FlowLayoutPanel();
        readonly Button okButton = new Button();
        readonly Button cancelButton = new Button();

        readonly ListRow[] rows;
        readonly bool hasSecondLine;
        readonly float dpiScale;
        readonly Font titleFont;
        readonly Font detailFont;
        readonly Font badgeFont;
        readonly Icon appIcon;
        readonly int titleHeight;
        readonly int detailHeight;

        int hoveredIndex = -1;
        int choice = -1;

        public static int Ask(
            string intro,
            string[] rows,
            string cancelText,
            Size size,
            Size minimum)
        {
            ListRow[] items = new ListRow[rows.Length];
            for (int i = 0; i < rows.Length; i++)
            {
                var item = new ListRow();
                item.Title = rows[i] ?? "";
                items[i] = item;
            }
            return Ask(intro, items, cancelText, size, minimum);
        }

        public static int Ask(
            string intro,
            ListRow[] rows,
            string cancelText,
            Size size,
            Size minimum)
        {
            using (ListForm form = new ListForm(intro, rows, cancelText, size, minimum))
            {
                form.ShowDialog();
                return form.choice;
            }
        }

        ListForm(string intro, ListRow[] rows, string cancelText, Size size, Size minimum)
        {
            this.rows = rows ?? new ListRow[0];
            for (int i = 0; i < this.rows.Length; i++)
            {
                if (this.rows[i] != null && this.rows[i].HasSecondLine)
                {
                    hasSecondLine = true;
                    break;
                }
            }

            Font = SystemFonts.MessageBoxFont;
            using (Graphics g = CreateGraphics())
            {
                dpiScale = Math.Max(1.0f, g.DpiX / 96.0f);
                titleFont = MakeFont(Font, hasSecondLine ? 1.24f : 1.05f, hasSecondLine ? FontStyle.Bold : FontStyle.Regular, g.DpiY);
                detailFont = MakeFont(Font, 0.88f, FontStyle.Regular, g.DpiY);
                badgeFont = MakeFont(Font, 0.78f, FontStyle.Bold, g.DpiY);

                titleHeight = MeasureLineHeight(g, titleFont);
                detailHeight = MeasureLineHeight(g, detailFont);
            }

            bool highContrast = SystemInformation.HighContrast;
            Text = "OSWarp";
            appIcon = Icon.ExtractAssociatedIcon(Application.ExecutablePath);
            if (appIcon != null)
                Icon = appIcon;
            StartPosition = FormStartPosition.CenterScreen;
            if (!highContrast)
                BackColor = Color.FromArgb(245, 245, 245);

            Rectangle workArea = Screen.FromPoint(Cursor.Position).WorkingArea;
            int maxW = Math.Max(320, (int)(workArea.Width * 0.85f));
            int maxH = Math.Max(240, (int)(workArea.Height * 0.85f));
            int minW = Math.Min(Scale(minimum.Width), maxW);
            int minH = Math.Min(Scale(minimum.Height), maxH);
            int targetW = Math.Min(Math.Max(Scale(size.Width), minW), maxW);
            int targetH = Math.Min(Math.Max(Scale(size.Height), minH), maxH);
            ClientSize = new Size(targetW, targetH);
            MinimumSize = new Size(minW, minH);
            Padding = new Padding(Scale(16));

            info.AutoSize = true;
            info.Dock = DockStyle.Top;
            info.Padding = new Padding(0, 0, 0, Scale(12));
            info.Text = intro;

            listFrame.Dock = DockStyle.Fill;
            listFrame.Padding = new Padding(1);
            listFrame.BackColor = highContrast ? SystemColors.WindowFrame : Color.FromArgb(218, 218, 218);

            list.Dock = DockStyle.Fill;
            list.BorderStyle = BorderStyle.None;
            list.DrawMode = DrawMode.OwnerDrawFixed;
            list.IntegralHeight = false;
            list.SelectionMode = SelectionMode.One;
            list.BackColor = highContrast ? SystemColors.Window : Color.White;
            list.ItemHeight = ComputeItemHeight();
            for (int i = 0; i < this.rows.Length; i++)
                list.Items.Add(this.rows[i] ?? new ListRow());
            list.DrawItem += DrawListItem;
            list.SelectedIndexChanged += SelectionChanged;
            list.MouseMove += ListMouseMove;
            list.MouseLeave += ListMouseLeave;
            list.MouseDoubleClick += ListMouseDoubleClick;
            list.Resize += delegate { list.Invalidate(); };

            buttons.AutoSize = true;
            buttons.WrapContents = false;
            buttons.FlowDirection = FlowDirection.RightToLeft;
            buttons.Dock = DockStyle.Bottom;
            buttons.Padding = new Padding(0, Scale(12), 0, 0);

            Size buttonMin = new Size(Scale(84), Scale(30));
            okButton.Text = "OK";
            okButton.AutoSize = true;
            okButton.MinimumSize = buttonMin;
            okButton.Padding = new Padding(Scale(10), Scale(2), Scale(10), Scale(2));
            okButton.Margin = new Padding(Scale(8), 0, 0, 0);
            okButton.Enabled = false;
            okButton.Click += OkClicked;

            cancelButton.Text = cancelText;
            cancelButton.AutoSize = true;
            cancelButton.MinimumSize = buttonMin;
            cancelButton.Padding = new Padding(Scale(10), Scale(2), Scale(10), Scale(2));
            cancelButton.Margin = new Padding(0);
            cancelButton.Click += delegate { Close(); };

            AcceptButton = okButton;
            CancelButton = cancelButton;

            listFrame.Controls.Add(list);
            Controls.Add(listFrame);
            Controls.Add(info);
            Controls.Add(buttons);
            buttons.Controls.Add(cancelButton);
            buttons.Controls.Add(okButton);
        }

        protected override void Dispose(bool disposing)
        {
            if (disposing)
            {
                if (titleFont != null)
                    titleFont.Dispose();
                if (detailFont != null)
                    detailFont.Dispose();
                if (badgeFont != null)
                    badgeFont.Dispose();
                if (appIcon != null)
                    appIcon.Dispose();
            }
            base.Dispose(disposing);
        }

        int Scale(int logical)
        {
            return Math.Max(1, (int)Math.Round(logical * dpiScale));
        }

        static Font MakeFont(Font baseFont, float multiplier, FontStyle style, float dpiY)
        {
            float points = Math.Max(7.0f, baseFont.SizeInPoints * multiplier);
            float pixels = Math.Max(9.0f, points * dpiY / 72.0f);
            try
            {
                return new Font(baseFont.FontFamily, pixels, style, GraphicsUnit.Pixel);
            }
            catch (ArgumentException)
            {
                return new Font(baseFont.FontFamily, pixels, FontStyle.Regular, GraphicsUnit.Pixel);
            }
        }

        static int MeasureLineHeight(Graphics g, Font font)
        {
            Size measured = TextRenderer.MeasureText(g, "Ag", font, new Size(int.MaxValue, int.MaxValue), MeasureFlags);
            return Math.Max(measured.Height, (int)Math.Ceiling(font.GetHeight(g)));
        }

        int ComputeItemHeight()
        {
            int padY = Scale(10);
            if (!hasSecondLine)
                return padY * 2 + titleHeight;
            int gap = Scale(4);
            return padY * 2 + titleHeight + gap + detailHeight;
        }

        void DrawListItem(object sender, DrawItemEventArgs e)
        {
            if (e.Index < 0 || e.Index >= rows.Length)
                return;
            Rectangle bounds = e.Bounds;
            if (bounds.Width <= 0 || bounds.Height <= 0)
                return;

            // Paint into an opaque (0,0)-origin bitmap matching the target DPI so GDI
            // TextRenderer and GDI+ share coordinates, preserve ClearType, and never flicker.
            using (Bitmap buffer = new Bitmap(bounds.Width, bounds.Height, PixelFormat.Format32bppRgb))
            {
                buffer.SetResolution(e.Graphics.DpiX, e.Graphics.DpiY);
                using (Graphics g = Graphics.FromImage(buffer))
                    PaintRow(g, new Rectangle(0, 0, bounds.Width, bounds.Height), e.Index, e.State);
                e.Graphics.DrawImageUnscaled(buffer, bounds.Location);
            }
        }

        void PaintRow(Graphics g, Rectangle bounds, int index, DrawItemState state)
        {
            ListRow row = rows[index] ?? new ListRow();
            bool selected = (state & DrawItemState.Selected) != 0;
            bool hovered = !selected && index == hoveredIndex;
            bool highContrast = SystemInformation.HighContrast;

            Color bgColor;
            Color titleColor;
            Color detailColor;
            Color subtleColor;
            if (highContrast)
            {
                bgColor = selected ? SystemColors.Highlight : SystemColors.Window;
                titleColor = selected ? SystemColors.HighlightText : SystemColors.WindowText;
                detailColor = titleColor;
                subtleColor = selected ? SystemColors.HighlightText : SystemColors.GrayText;
            }
            else
            {
                bgColor = selected
                    ? Color.FromArgb(234, 243, 252)
                    : (hovered ? Color.FromArgb(246, 248, 251) : Color.White);
                titleColor = Color.FromArgb(24, 24, 24);
                detailColor = selected ? Color.FromArgb(46, 46, 46) : Color.FromArgb(72, 72, 72);
                subtleColor = selected ? Color.FromArgb(92, 92, 92) : Color.FromArgb(124, 124, 124);
            }

            using (SolidBrush bgBrush = new SolidBrush(bgColor))
                g.FillRectangle(bgBrush, bounds);

            int padX = Scale(14);
            int padY = Scale(10);

            if (selected && !highContrast)
            {
                int barW = Scale(3);
                int barInsetY = Scale(6);
                Rectangle bar = new Rectangle(
                    bounds.X + Scale(2),
                    bounds.Y + barInsetY,
                    barW,
                    Math.Max(Scale(8), bounds.Height - barInsetY * 2));
                using (SolidBrush accentBrush = new SolidBrush(Color.FromArgb(0, 103, 192)))
                    g.FillRectangle(accentBrush, bar);
            }

            if (!highContrast && !selected && index < rows.Length - 1)
            {
                using (Pen divider = new Pen(Color.FromArgb(238, 238, 238)))
                    g.DrawLine(divider, bounds.Left + padX, bounds.Bottom - 1, bounds.Right - padX, bounds.Bottom - 1);
            }

            int left = bounds.X + padX;
            int right = bounds.Right - padX;
            int contentWidth = Math.Max(40, right - left);
            int titleTop = hasSecondLine ? bounds.Y + padY : bounds.Y + (bounds.Height - titleHeight) / 2;

            // Line 1: larger boot entry title + optional pill badge.
            int badgeWidth = 0;
            int badgeHeight = 0;
            int badgeGap = Scale(8);
            int badgePadX = Scale(7);
            int badgePadY = Scale(2);
            bool hasBadge = !string.IsNullOrEmpty(row.Badge);
            if (hasBadge)
            {
                Size badgeSize = TextRenderer.MeasureText(
                    g, row.Badge, badgeFont, new Size(contentWidth, titleHeight), MeasureFlags);
                badgeWidth = badgeSize.Width + badgePadX * 2;
                badgeHeight = Math.Min(titleHeight, badgeSize.Height + badgePadY * 2);
            }

            int maxTitleWidth = hasBadge
                ? Math.Max(40, contentWidth - badgeWidth - badgeGap)
                : contentWidth;
            string titleText = row.Title ?? "";
            Size measuredTitle = TextRenderer.MeasureText(
                g, titleText, titleFont, new Size(maxTitleWidth, titleHeight), MeasureFlags);
            int drawnTitleWidth = Math.Min(measuredTitle.Width, maxTitleWidth);

            Rectangle titleRect = new Rectangle(left, titleTop, maxTitleWidth, titleHeight);
            TextRenderer.DrawText(g, titleText, titleFont, titleRect, titleColor, DrawFlags);

            if (hasBadge && left + drawnTitleWidth + badgeGap + badgeWidth <= right)
            {
                Rectangle badgeRect = new Rectangle(
                    left + drawnTitleWidth + badgeGap,
                    titleTop + (titleHeight - badgeHeight) / 2,
                    badgeWidth,
                    badgeHeight);
                DrawBadge(g, badgeRect, row.Badge, selected, highContrast);
            }

            // Line 2: smaller container disk name + subtle boot entry id.
            if (hasSecondLine && row.HasSecondLine)
            {
                int detailTop = titleTop + titleHeight + Scale(4);
                bool hasDetail = !string.IsNullOrEmpty(row.Detail);
                bool hasSubtle = !string.IsNullOrEmpty(row.Subtle);
                if (hasDetail && hasSubtle)
                {
                    Size detailSize = TextRenderer.MeasureText(
                        g, row.Detail, detailFont, new Size(contentWidth, detailHeight), MeasureFlags);
                    int detailWidth = Math.Min(detailSize.Width, contentWidth);
                    Rectangle detailRect = new Rectangle(left, detailTop, detailWidth, detailHeight);
                    TextRenderer.DrawText(g, row.Detail, detailFont, detailRect, detailColor, DrawFlags);

                    int subtleLeft = left + detailWidth;
                    int subtleWidth = right - subtleLeft;
                    if (subtleWidth > Scale(40))
                    {
                        string subtleText = "  \u00B7  " + row.Subtle;
                        Rectangle subtleRect = new Rectangle(subtleLeft, detailTop, subtleWidth, detailHeight);
                        TextRenderer.DrawText(g, subtleText, detailFont, subtleRect, subtleColor, DrawFlags);
                    }
                }
                else if (hasDetail)
                {
                    Rectangle detailRect = new Rectangle(left, detailTop, contentWidth, detailHeight);
                    TextRenderer.DrawText(g, row.Detail, detailFont, detailRect, detailColor, DrawFlags);
                }
                else if (hasSubtle)
                {
                    Rectangle subtleRect = new Rectangle(left, detailTop, contentWidth, detailHeight);
                    TextRenderer.DrawText(g, row.Subtle, detailFont, subtleRect, subtleColor, DrawFlags);
                }
            }

            if (highContrast && (state & DrawItemState.Focus) != 0)
                ControlPaint.DrawFocusRectangle(g, bounds, titleColor, bgColor);
        }

        void DrawBadge(Graphics g, Rectangle rect, string text, bool selected, bool highContrast)
        {
            Color fill = highContrast
                ? (selected ? SystemColors.Window : SystemColors.Highlight)
                : (selected ? Color.FromArgb(207, 229, 250) : Color.FromArgb(228, 240, 252));
            Color border = highContrast
                ? (selected ? SystemColors.HighlightText : SystemColors.WindowFrame)
                : Color.FromArgb(182, 212, 244);
            Color fg = highContrast
                ? (selected ? SystemColors.WindowText : SystemColors.HighlightText)
                : Color.FromArgb(0, 82, 155);

            SmoothingMode previous = g.SmoothingMode;
            g.SmoothingMode = SmoothingMode.AntiAlias;
            try
            {
                int radius = Scale(4);
                Rectangle borderRect = new Rectangle(rect.X, rect.Y, Math.Max(1, rect.Width - 1), Math.Max(1, rect.Height - 1));
                using (GraphicsPath path = RoundedRect(borderRect, radius))
                using (SolidBrush fillBrush = new SolidBrush(fill))
                using (Pen borderPen = new Pen(border))
                {
                    g.FillPath(fillBrush, path);
                    g.DrawPath(borderPen, path);
                }
            }
            finally
            {
                g.SmoothingMode = previous;
            }

            TextRenderer.DrawText(
                g,
                text,
                badgeFont,
                rect,
                fg,
                TextFormatFlags.HorizontalCenter | TextFormatFlags.VerticalCenter
                | TextFormatFlags.SingleLine | TextFormatFlags.NoPrefix | TextFormatFlags.NoPadding);
        }

        static GraphicsPath RoundedRect(Rectangle rect, int radius)
        {
            var path = new GraphicsPath();
            int diameter = Math.Max(2, Math.Min(radius * 2, Math.Min(rect.Width, rect.Height)));
            Rectangle arc = new Rectangle(rect.Location, new Size(diameter, diameter));
            path.AddArc(arc, 180, 90);
            arc.X = rect.Right - diameter;
            path.AddArc(arc, 270, 90);
            arc.Y = rect.Bottom - diameter;
            path.AddArc(arc, 0, 90);
            arc.X = rect.Left;
            path.AddArc(arc, 90, 90);
            path.CloseFigure();
            return path;
        }

        void ListMouseMove(object sender, MouseEventArgs e)
        {
            int next = list.IndexFromPoint(e.Location);
            if (next < 0 || next >= rows.Length)
                next = -1;
            if (next == hoveredIndex)
                return;
            int previous = hoveredIndex;
            hoveredIndex = next;
            if (previous >= 0 && previous < list.Items.Count)
                list.Invalidate(list.GetItemRectangle(previous));
            if (hoveredIndex >= 0 && hoveredIndex < list.Items.Count)
                list.Invalidate(list.GetItemRectangle(hoveredIndex));
        }

        void ListMouseLeave(object sender, EventArgs e)
        {
            if (hoveredIndex < 0)
                return;
            int previous = hoveredIndex;
            hoveredIndex = -1;
            if (previous < list.Items.Count)
                list.Invalidate(list.GetItemRectangle(previous));
        }

        void ListMouseDoubleClick(object sender, MouseEventArgs e)
        {
            int hit = list.IndexFromPoint(e.Location);
            if (hit >= 0 && hit < rows.Length && list.SelectedIndex == hit)
                OkClicked(sender, e);
        }

        void SelectionChanged(object sender, EventArgs e)
        {
            okButton.Enabled = list.SelectedIndex >= 0 && list.SelectedIndex < rows.Length;
        }

        void OkClicked(object sender, EventArgs e)
        {
            if (list.SelectedIndex < 0 || list.SelectedIndex >= rows.Length)
                return;
            choice = list.SelectedIndex;
            DialogResult = DialogResult.OK;
            Close();
        }
    }
}
