using System;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.IO;
using System.Threading;
using System.Windows.Forms;
using Blues19.CodexInstaller;

namespace CodexUsageOverlay
{
    // A compact, anchored view of the embedded MSIX updater. The full updater
    // remains available for proxy and offline-package workflows, while the
    // common check/download/install path stays beside the overlay.
    internal sealed class CodexMsixUpdatePanelForm : Form
    {
        private readonly Logger log;
        private readonly Label stateLabel;
        private readonly Label installedLabel;
        private readonly Label latestLabel;
        private readonly Label detailLabel;
        private readonly ProgressBar progress;
        private readonly Button checkButton;
        private readonly Button updateButton;
        private readonly Button downloadButton;
        private readonly Button bitwardenButton;
        private readonly Button installButton;
        private readonly Button moreButton;
        private readonly Button closeButton;
        private readonly TextBox logBox;
        private readonly TableLayoutPanel rootLayout;
        private readonly TableLayoutPanel actionLayout;
        private Button[] actionButtons;
        private Button[] codexButtons, claudeButtons, claudeStoreButtons, laidOutButtons;
        private readonly TabControl productTabs;
        private readonly BatchProductList productList;
        private readonly ImageList productIcons;
        private readonly string[][] tabStatus = { new[] { "准备就绪", "本机：待检查", "最新：待检查", "点击“检查版本”后获取官方最新包。" }, new[] { "准备就绪", "Claude 官网版", "Anthropic 官方", "下载完整安装包，验证签名并更新官网版。" }, new[] { "准备就绪", "Claude 商店版", "微软商店", "商店版与官网版属于不同安装系列；检测到官网版时不会安装。" } };
        private int displayedTab;
        private int workTab;
        private readonly int[] tabProgress = new int[3];
        private readonly bool[] tabIndeterminate = new bool[3];
        private readonly Button claudeButton;
        private readonly Button claudeStoreButton;
        private readonly Button claudeStoreInstallButton;
        private readonly CheckBox cleanupCheckbox;
        private readonly CheckBox proxyCheckbox;
        private readonly PackageCleanup packageCleanup = new PackageCleanup();
        private bool cleanupRequested;
        private readonly Button claudeCheckButton, claudeDownloadButton, claudeInstallButton;
        private readonly Button storeCheckButton, storeDownloadButton, storeInstallButton;
        private string claudePackagePath, storePackagePath;
        private PackageInfo storePackage;
        private readonly Func<CancellationToken, string> downloadBitwarden;
        private readonly Func<string, CancellationToken, bool> installBitwarden;
        private readonly Func<CancellationToken, string> downloadClaude;
        private readonly Func<string, CancellationToken, bool> installClaude;
        private bool reflowingActions;
        private readonly ToolTip detailToolTip;
        private CancellationTokenSource cancel;
        private Thread worker;
        private PackageInfo latest;
        private string packagePath;
        private bool busy;
        internal bool IsBusy { get { return busy; } }
        private Color surfaceTop = Color.FromArgb(252, 253, 255);
        private Color surfaceBottom = Color.FromArgb(236, 242, 250);
        private Color accent = Color.FromArgb(96, 104, 211);
        private Color ink = Color.FromArgb(52, 61, 78);
        private Color secondaryInk = Color.FromArgb(73, 86, 105);
        private Color controlFill = Color.White;
        private Color controlBorder = Color.FromArgb(216, 224, 235);
        private Color selectedFill = Color.FromArgb(233, 240, 252);
        private float hostDpiScale = 1f;
        private string appliedThemeKey = String.Empty;
        // Keep the updater at the same logical canvas as the inline settings panel.
        private const int SettingsPanelLogicalWidth = 688;
        private const int SettingsPanelLogicalHeight = 446;

        internal CodexMsixUpdatePanelForm() : this(null, null) { }

        internal CodexMsixUpdatePanelForm(Func<CancellationToken, string> downloadBitwarden,
            Func<string, CancellationToken, bool> installBitwarden) : this(downloadBitwarden, installBitwarden, null, null) { }

        internal CodexMsixUpdatePanelForm(Func<CancellationToken, string> downloadBitwarden,
            Func<string, CancellationToken, bool> installBitwarden, Func<CancellationToken, string> downloadClaude,
            Func<string, CancellationToken, bool> installClaude)
        {
            this.downloadBitwarden = downloadBitwarden ?? new Func<CancellationToken, string>(DownloadBitwardenPackage);
            this.installBitwarden = installBitwarden ?? new Func<string, CancellationToken, bool>(InstallBitwardenPackage);
            this.downloadClaude = downloadClaude ?? DownloadOfficialClaude;
            this.installClaude = installClaude ?? InstallClaudePackage;
            log = new Logger(true);
            log.Appended += OnLogAppended;
            // Let WinForms apply the Per-Monitor-V2 DPI factor once. Applying a
            // second host ratio here made text larger without reflowing the old
            // fixed-coordinate controls on some Windows installations.
            AutoScaleMode = AutoScaleMode.Dpi;
            AutoScaleDimensions = new SizeF(96f, 96f);
            FormBorderStyle = FormBorderStyle.None;
            StartPosition = FormStartPosition.Manual;
            ShowInTaskbar = false;
            Font = UiRendering.CreateTextFont(UiRendering.PreferredFontName, 9f, FontStyle.Regular);
            ClientSize = new Size(SettingsPanelLogicalWidth, SettingsPanelLogicalHeight);
            MinimumSize = Size.Empty;
            DoubleBuffered = true;
            KeyPreview = true;
            Padding = new Padding(16, 14, 16, 14);

            TableLayoutPanel root = new TableLayoutPanel();
            rootLayout = root;
            root.Dock = DockStyle.Fill;
            root.ColumnCount = 1;
            root.RowCount = 8;
            root.Margin = Padding.Empty;
            root.Padding = Padding.Empty;
            root.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            root.RowStyles.Add(new RowStyle(SizeType.Absolute, 34f));
            root.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            root.RowStyles.Add(new RowStyle(SizeType.Absolute, 64f));
            root.RowStyles.Add(new RowStyle(SizeType.Absolute, 6f));
            root.RowStyles.Add(new RowStyle(SizeType.Absolute, 44f));
            root.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            root.RowStyles.Add(new RowStyle(SizeType.Percent, 100f));
            Controls.Add(root);

            TableLayoutPanel header = new TableLayoutPanel();
            header.Dock = DockStyle.Fill;
            header.AutoSize = true;
            header.ColumnCount = 2;
            header.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100f));
            header.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));

            FlowLayoutPanel heading = new FlowLayoutPanel();
            heading.AutoSize = true;
            heading.FlowDirection = FlowDirection.TopDown;
            heading.WrapContents = false;
            heading.Dock = DockStyle.Fill;
            heading.Margin = Padding.Empty;
            Label title = CreateLabel("桌面应用更新器", 11f, FontStyle.Bold, true);
            Label subtitle = CreateLabel("官方 MSIX · 安装包默认保存到桌面", 8.5f, FontStyle.Regular, true);
            subtitle.Name = "UpdaterSubtitle";
            title.Margin = new Padding(0, 0, 0, 2);
            subtitle.Margin = Padding.Empty;
            heading.Controls.Add(title);
            heading.Controls.Add(subtitle);
            header.Controls.Add(heading, 0, 0);

            closeButton = CreateCloseButton();
            closeButton.AutoSize = false;
            closeButton.Size = new Size(30, 30);
            closeButton.MinimumSize = closeButton.Size;
            closeButton.Margin = new Padding(10, 0, 0, 0);
            closeButton.Click += delegate { Hide(); };
            header.Controls.Add(closeButton, 1, 0);
            root.Controls.Add(header, 0, 0);

            productTabs = new TabControl { Dock = DockStyle.Fill, Margin = Padding.Empty };
            productIcons = new ImageList { ColorDepth = ColorDepth.Depth32Bit, ImageSize = new Size(16, 16) };
            using (Stream codexIcon = typeof(CodexMsixUpdatePanelForm).Assembly.GetManifestResourceStream("CodexUsageOverlay.CodexTab.png"))
            using (Stream claudeIcon = typeof(CodexMsixUpdatePanelForm).Assembly.GetManifestResourceStream("CodexUsageOverlay.ClaudeTab.png"))
            using (Image codexImage = Image.FromStream(codexIcon))
            using (Image claudeImage = Image.FromStream(claudeIcon))
            {
                productIcons.Images.Add((Image)codexImage.Clone());
                productIcons.Images.Add((Image)claudeImage.Clone());
            }
            productTabs.ImageList = productIcons;
            productTabs.TabPages.Add("Codex");
            productTabs.TabPages.Add("Claude 官网版");
            productTabs.TabPages.Add("Claude 商店版");
            productTabs.TabPages[0].ImageIndex = 0;
            productTabs.TabPages[1].ImageIndex = 1;
            productTabs.TabPages[2].ImageIndex = 1;
            productTabs.SelectedIndexChanged += delegate { SwitchProductTab(); };
            productList = new BatchProductList();
            root.Controls.Add(productList, 0, 1);

            TableLayoutPanel status = new TableLayoutPanel();
            status.AutoSize = true;
            status.Dock = DockStyle.Fill;
            status.ColumnCount = 3;
            status.Margin = new Padding(0, 10, 0, 0);
            status.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
            status.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 50f));
            status.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 50f));
            stateLabel = CreateLabel("准备就绪", 9.5f, FontStyle.Bold, true);
            installedLabel = CreateLabel("勾选需要下载的产品", 9f, FontStyle.Regular, false);
            latestLabel = CreateLabel("仅检查已勾选产品", 9f, FontStyle.Regular, false);
            stateLabel.Margin = new Padding(0, 0, 12, 0);
            installedLabel.Margin = new Padding(0, 0, 10, 0);
            latestLabel.Margin = Padding.Empty;
            status.Controls.Add(stateLabel, 0, 0);
            status.Controls.Add(installedLabel, 1, 0);
            status.Controls.Add(latestLabel, 2, 0);
            root.Controls.Add(status, 0, 2);

            detailLabel = CreateLabel("选择产品后，可同时下载多个安装包。", 9f, FontStyle.Regular, false);
            detailLabel.Dock = DockStyle.Fill;
            detailLabel.Margin = new Padding(0, 6, 0, 0);
            detailToolTip = new ToolTip();
            detailToolTip.SetToolTip(detailLabel, detailLabel.Text);
            root.Controls.Add(detailLabel, 0, 3);

            progress = new ProgressBar();
            progress.Dock = DockStyle.Fill;
            progress.Margin = new Padding(0, 6, 0, 0);
            progress.Style = ProgressBarStyle.Continuous;
            progress.AccessibleName = "下载进度";
            root.Controls.Add(progress, 0, 4);

            // Keep explicit cells so enlarged fonts cannot wrap just one label.
            // Narrow panels use two complete rows instead of clipping Bitwarden.
            TableLayoutPanel actions = new TableLayoutPanel();
            actionLayout = actions;
            actions.AutoSize = false;
            actions.Dock = DockStyle.Fill;
            actions.Margin = new Padding(0, 11, 0, 0);
            actions.Padding = Padding.Empty;
            actions.RowCount = 1;
            actions.ColumnCount = 6;
            actions.RowStyles.Add(new RowStyle(SizeType.Percent, 100f));
            for (int index = 0; index < 6; index++)
                actions.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100f / 6));
            checkButton = CreateButton("检查版本", false);
            updateButton = CreateButton("一键更新", true);
            downloadButton = CreateButton("仅下载", false);
            bitwardenButton = CreateButton("安装 Bitwarden", false);
            bitwardenButton.AccessibleDescription = "从微软商店下载并校验后自动安装 Bitwarden";
            detailToolTip.SetToolTip(bitwardenButton, bitwardenButton.AccessibleDescription);
            claudeButton = CreateButton("更新官网版", false);
            claudeCheckButton = CreateButton("检查版本", false);
            claudeDownloadButton = CreateButton("仅下载", false);
            claudeInstallButton = CreateButton("安装已下载包", false);
            claudeCheckButton.Click += delegate { StartWork(CheckOfficialClaude); };
            claudeDownloadButton.Click += delegate { StartWork(DownloadOfficialOnly); };
            claudeInstallButton.Click += delegate { StartWork(InstallOfficialOnly); };
            claudeButton.AccessibleDescription = "下载 Anthropic 官方完整 MSIX 并验证签名后更新官网版";
            detailToolTip.SetToolTip(claudeButton, claudeButton.AccessibleDescription);
            claudeStoreButton = CreateButton("打开微软商店", false);
            claudeStoreInstallButton = CreateButton("更新商店版", false);
            storeCheckButton = CreateButton("检查版本", false);
            storeDownloadButton = CreateButton("仅下载", false);
            storeInstallButton = CreateButton("安装已下载包", false);
            storeCheckButton.Click += delegate { StartWork(CheckClaudeStore); };
            storeDownloadButton.Click += delegate { StartWork(DownloadClaudeStoreOnly); };
            storeInstallButton.Click += delegate { StartWork(InstallClaudeStoreOnly); };
            claudeStoreInstallButton.Click += delegate { StartWork(DownloadAndInstallClaudeStore); };
            claudeStoreButton.Click += delegate
            {
                try { System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(
                    "ms-windows-store://pdp/?ProductId=9P6K58THS811") { UseShellExecute = true }); }
                catch (Exception ex) { SetStatus("商店无法打开", ex.Message, 0, false); }
            };
            installButton = CreateButton("安装桌面包", false);
            moreButton = CreateButton("更多选项", false);
            checkButton.Click += delegate { StartBatch("check"); };
            updateButton.Click += delegate { StartBatch("update"); };
            downloadButton.Click += delegate { StartBatch("download"); };
            bitwardenButton.Click += delegate { StartWork(DownloadAndInstallBitwarden); };
            claudeButton.Click += delegate { StartWork(DownloadAndInstallClaude); };
            installButton.Click += delegate { StartSelectedInstall(); };
            moreButton.Click += delegate {
                EmbeddedUpdaterHost.Show(this);
                if (!IsDisposed) { cleanupCheckbox.Checked = PackageCleanup.Enabled; proxyCheckbox.Checked = ProductProxyPolicy.Enabled; productList.ReloadSelection(); }
            };
            actions.Controls.Add(checkButton, 0, 0);
            actions.Controls.Add(updateButton, 1, 0);
            actions.Controls.Add(downloadButton, 2, 0);
            actions.Controls.Add(bitwardenButton, 3, 0);
            actions.Controls.Add(installButton, 4, 0);
            actions.Controls.Add(moreButton, 5, 0);
            installButton.Text = "安装本地包";
            codexButtons = new[] { checkButton, updateButton, downloadButton, installButton, moreButton };
            claudeButtons = new[] { claudeCheckButton, claudeButton, claudeDownloadButton, claudeInstallButton };
            claudeStoreButtons = new[] { storeCheckButton, claudeStoreInstallButton, storeDownloadButton, storeInstallButton, claudeStoreButton };
            actionButtons = codexButtons;
            root.Controls.Add(actions, 0, 5);

            cleanupCheckbox = new CheckBox { Text = "更新成功后删除本次下载的安装包", AutoSize = true,
                Margin = new Padding(0, 4, 0, 0), Checked = PackageCleanup.Enabled };
            cleanupCheckbox.CheckedChanged += delegate {
                try { PackageCleanup.Enabled = cleanupCheckbox.Checked; }
                catch (Exception ex) { log.Warn("无法保存安装包清理选项：" + ex.Message); }
            };
            proxyCheckbox = new CheckBox { Text = "Claude 官网走代理，其他直连", AutoSize = true,
                Margin = new Padding(16, 4, 0, 0), Checked = ProductProxyPolicy.Enabled };
            proxyCheckbox.CheckedChanged += delegate {
                try { ProductProxyPolicy.Enabled = proxyCheckbox.Checked; }
                catch (Exception ex) { log.Warn("无法保存代理分流选项：" + ex.Message); }
            };
            var options = new FlowLayoutPanel { Dock = DockStyle.Fill, AutoSize = true, WrapContents = true, Margin = Padding.Empty };
            options.Controls.Add(cleanupCheckbox); options.Controls.Add(proxyCheckbox);
            root.Controls.Add(options, 0, 6);

            logBox = new TextBox();
            logBox.Multiline = true;
            logBox.ReadOnly = true;
            logBox.ScrollBars = ScrollBars.Vertical;
            logBox.BorderStyle = BorderStyle.None;
            logBox.Dock = DockStyle.Fill;
            logBox.MinimumSize = new Size(0, 64);
            logBox.Margin = new Padding(0, 12, 0, 0);
            logBox.Font = UiRendering.CreateTextFont(UiRendering.PreferredFontName, 8.5f, FontStyle.Regular);
            logBox.AccessibleName = "更新日志";
            root.Controls.Add(logBox, 0, 7);
            ReflowTextRows();
            log.Info("下载工具已展开。安装包默认保存到桌面。");
        }

        protected override CreateParams CreateParams
        {
            get
            {
                CreateParams parameters = base.CreateParams;
                parameters.ClassStyle |= 0x00020000;
                return parameters;
            }
        }

        internal void ApplyTheme(OverlaySettings settings)
        {
            if (settings == null) return;
            string themeKey = (settings.Theme ?? String.Empty) + "|" +
                settings.CustomBackgroundArgb.ToString();
            if (String.Equals(themeKey, appliedThemeKey, StringComparison.Ordinal))
                return;
            appliedThemeKey = themeKey;
            // Use the same semantic roles as settings, including readable action ink.
            accent = UiRendering.PanelPrimaryColor(settings);
            secondaryInk = UiRendering.PanelSecondaryInkColor(settings);
            controlFill = UiRendering.PanelColor(settings, 4);
            controlBorder = UiRendering.PanelColor(settings, 2);
            selectedFill = UiRendering.PanelColor(settings, 5);
            surfaceTop = UiRendering.ResolveExpandedSettingsSurfaceColor(settings);
            surfaceBottom = surfaceTop;
            ink = UiRendering.ResolveExpandedSettingsInkColor(settings);
            BackColor = surfaceTop;
            ForeColor = ink;
            ApplySurfaceTheme(this);
            logBox.BackColor = controlFill;
            logBox.ForeColor = ink;
            ApplyButtonTheme(checkButton, false);
            ApplyButtonTheme(updateButton, true);
            ApplyButtonTheme(downloadButton, false);
            ApplyButtonTheme(bitwardenButton, false);
            ApplyButtonTheme(claudeButton, false);
            ApplyButtonTheme(claudeStoreButton, false);
            ApplyButtonTheme(claudeStoreInstallButton, false);
            ApplyButtonTheme(claudeCheckButton, false); ApplyButtonTheme(claudeDownloadButton, false); ApplyButtonTheme(claudeInstallButton, false);
            ApplyButtonTheme(storeCheckButton, false); ApplyButtonTheme(storeDownloadButton, false); ApplyButtonTheme(storeInstallButton, false);
            ApplyButtonTheme(installButton, false);
            ApplyButtonTheme(moreButton, false);
            ApplyCloseButtonTheme();
            Invalidate();
        }

        private bool IsLightSurface
        {
            get { return surfaceTop.GetBrightness() >= 0.55f; }
        }

        private void ApplySurfaceTheme(Control control)
        {
            if (control == null) return;
            TableLayoutPanel table = control as TableLayoutPanel;
            FlowLayoutPanel flow = control as FlowLayoutPanel;
            if (table != null || flow != null)
                control.BackColor = surfaceTop;

            Label label = control as Label;
            if (label != null)
                label.ForeColor = ReferenceEquals(label, detailLabel) || label.Name == "UpdaterSubtitle"
                    ? secondaryInk : ink;

            foreach (Control child in control.Controls)
                ApplySurfaceTheme(child);
        }

        internal void UpdateAnchor(Rectangle overlayBounds, Rectangle workingArea, bool openAbove)
        {
            // Inherit both horizontal edges from the toolbar, before and after Show().
            // Do not snap back to the standalone preview width on the next tick.
            int preferredWidth = Math.Max(1, overlayBounds.Width);
            int preferredHeight = Visible
                ? (int)Math.Round(SettingsPanelLogicalHeight * hostDpiScale) : Height;
            int fittedWidth = Math.Min(preferredWidth, Math.Max(1, workingArea.Width - 8));
            int fittedHeight = Math.Min(preferredHeight, Math.Max(1, workingArea.Height - 8));
            if (Width != fittedWidth || Height != fittedHeight)
                Size = new Size(fittedWidth, fittedHeight);
            Rectangle target = OverlayInteraction.GetAttachedDownloadBounds(overlayBounds, Size, workingArea, openAbove);
            int left = target.Left;
            int top = target.Top;
            if (Left != left || Top != top)
                SetBounds(left, top, Width, Height, BoundsSpecified.Location);
        }

        internal void ApplyHostDpiScale(float scale)
        {
            // Retained for the overlay call site. Per-Monitor-V2 autoscaling owns
            // both bounds and fonts now; manually scaling here would double-scale
            // the text and reintroduce the clipped high-DPI layout.
            hostDpiScale = Math.Max(0.75f, Math.Min(3f, scale));
            ReflowTextRows();
        }

        internal void ScalePreviewForDpi(float scale)
        {
            // Offline preview only: simulate WinForms' control scaling without
            // changing the user's display settings.
            AutoScaleMode = AutoScaleMode.None;
            Scale(new SizeF(scale, scale));
            ScalePreviewFonts(this, scale);
            ClientSize = new Size((int)Math.Round(SettingsPanelLogicalWidth * scale),
                (int)Math.Round(SettingsPanelLogicalHeight * scale));
            ReflowTextRows();
        }

        private static void ScalePreviewFonts(Control control, float scale)
        {
            // Scale children before parents so inherited fonts are not multiplied twice.
            foreach (Control child in control.Controls)
                ScalePreviewFonts(child, scale);
            Font original = control.Font;
            control.Font = UiRendering.CreateTextFont(original.FontFamily.Name, original.SizeInPoints * scale,
                original.Style);
        }

        internal void ShowFailurePreview()
        {
            stateLabel.Text = "失败";
            installedLabel.Text = "本机：26.917.6896.0";
            latestLabel.Text = "最新：26.917.8451.0";
            detailLabel.Text = "连不上微软的下载服务器 dl.delivery.mp.microsoft.com。";
            detailToolTip.SetToolTip(detailLabel, detailLabel.Text);
            logBox.Text = "经依次尝试过 HTTP / HTTPS / 绝对域名写法，都不通。请开启你的代理或加速工具后重试，或点“网络设置”把代理地址填进去。";
        }

        internal void AssertPreviewLayout()
        {
            foreach (Button button in actionButtons)
            {
                Size textSize = TextRenderer.MeasureText(button.Text, button.Font);
                if (button.Height < button.Font.Height + button.Padding.Vertical + 4 ||
                    button.Width < textSize.Width + button.Padding.Horizontal)
                    throw new InvalidOperationException("DPI 布局裁切了按钮：" + button.Text);
            }
            if (logBox.Top < actionLayout.Bottom)
                throw new InvalidOperationException("DPI 布局让日志区覆盖按钮。");
        }

        private void ReflowTextRows()
        {
            if (rootLayout == null || detailLabel == null || actionButtons == null || reflowingActions) return;
            reflowingActions = true;
            try
            {
                // TableLayoutPanel's absolute rows are pixels, not font-relative.
                // Recompute them after WinForms applies the monitor's DPI/font scale.
                rootLayout.RowStyles[1].Height = Math.Max(108, productList.Font.Height * 4 + 24);
                rootLayout.RowStyles[3].Height = Math.Max(48, detailLabel.Font.Height * 3 + 10);
                int minimumCell = 0;
                foreach (Button button in actionButtons)
                    minimumCell = Math.Max(minimumCell, TextRenderer.MeasureText(button.Text, button.Font).Width + button.Padding.Horizontal + 4);
                int available = ClientSize.Width - Padding.Horizontal;
                int columns = available >= minimumCell * actionButtons.Length ? actionButtons.Length : 3;
                int rows = (actionButtons.Length + columns - 1) / columns;
                if (actionLayout.ColumnCount != columns || !Object.ReferenceEquals(laidOutButtons, actionButtons))
                {
                    actionLayout.SuspendLayout();
                    actionLayout.Controls.Clear();
                    actionLayout.ColumnStyles.Clear();
                    actionLayout.RowStyles.Clear();
                    actionLayout.ColumnCount = columns;
                    actionLayout.RowCount = rows;
                    for (int column = 0; column < columns; column++)
                        actionLayout.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100f / columns));
                    for (int row = 0; row < rows; row++)
                        actionLayout.RowStyles.Add(new RowStyle(SizeType.Percent, 100f / rows));
                    for (int index = 0; index < actionButtons.Length; index++)
                        actionLayout.Controls.Add(actionButtons[index], index % columns, index / columns);
                    laidOutButtons = actionButtons;
                    actionLayout.ResumeLayout();
                }
                int actionHeight = checkButton.Font.Height + checkButton.Padding.Vertical + 10;
                rootLayout.RowStyles[5].Height = Math.Max(44,
                    actionLayout.Margin.Top + actionHeight * rows);
            }
            finally { reflowingActions = false; }
        }

        private void SwitchProductTab()
        {
            if (actionButtons == null || stateLabel == null) return;
            tabStatus[displayedTab] = new[] { stateLabel.Text, installedLabel.Text, latestLabel.Text, detailLabel.Text };
            displayedTab = productTabs.SelectedIndex;
            actionButtons = displayedTab == 0 ? codexButtons : displayedTab == 1 ? claudeButtons : claudeStoreButtons;
            string[] status = tabStatus[displayedTab];
            stateLabel.Text = status[0]; installedLabel.Text = status[1]; latestLabel.Text = status[2]; detailLabel.Text = status[3];
            detailToolTip.SetToolTip(detailLabel, detailLabel.Text);
            progress.Style = tabIndeterminate[displayedTab] ? ProgressBarStyle.Marquee : ProgressBarStyle.Continuous;
            if (!tabIndeterminate[displayedTab]) progress.Value = tabProgress[displayedTab];
            ReflowTextRows();
        }

        protected override void OnResize(EventArgs e)
        {
            base.OnResize(e);
            ReflowTextRows();
        }

        internal Rectangle OffsetForHostMove(int horizontalOffset, int verticalOffset)
        {
            return new Rectangle(Left + horizontalOffset, Top + verticalOffset, Width, Height);
        }

        protected override void OnPaintBackground(PaintEventArgs e)
        {
            Rectangle bounds = ClientRectangle;
            using (LinearGradientBrush background = new LinearGradientBrush(bounds,
                surfaceTop, surfaceBottom, LinearGradientMode.Vertical))
                e.Graphics.FillRectangle(background, bounds);
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            e.Graphics.SmoothingMode = SmoothingMode.AntiAlias;
            using (GraphicsPath border = RoundedRectangle(new Rectangle(0, 0,
                Math.Max(1, Width - 1), Math.Max(1, Height - 1)), 12))
            using (Pen pen = new Pen(controlBorder, 1f))
                e.Graphics.DrawPath(pen, border);
            base.OnPaint(e);
        }

        protected override void OnFormClosing(FormClosingEventArgs e)
        {
            if (busy)
            {
                e.Cancel = true;
                Hide();
                return;
            }
            base.OnFormClosing(e);
        }

        protected override void OnKeyDown(KeyEventArgs e)
        {
            if (e.KeyCode == Keys.Escape)
            {
                Hide();
                e.Handled = true;
                e.SuppressKeyPress = true;
            }
            base.OnKeyDown(e);
        }

        protected override void Dispose(bool disposing)
        {
            if (disposing)
            {
                if (cancel != null) cancel.Cancel();
                log.Appended -= OnLogAppended;
                if (detailToolTip != null) detailToolTip.Dispose();
                if (productIcons != null) productIcons.Dispose();
            }
            base.Dispose(disposing);
        }

        private void StartWork(Action<CancellationToken> action)
        {
            if (busy) return;
            if (cancel != null) cancel.Dispose();
            cancel = new CancellationTokenSource();
            workTab = displayedTab;
            cleanupRequested = cleanupCheckbox.Checked;
            SetBusy(true);
            worker = new Thread(delegate ()
            {
                try
                {
                    action(cancel.Token);
                }
                catch (OperationCanceledException)
                {
                    SetStatus("已取消", "操作已取消。", 0, false);
                    log.Warn("下载操作已取消。");
                }
                catch (Exception ex)
                {
                    SetStatus("失败", FirstLine(ex.Message), 0, false);
                    log.Error(ex.Message);
                }
                finally
                {
                    SetBusy(false);
                }
            });
            worker.IsBackground = true;
            worker.SetApartmentState(ApartmentState.STA);
            worker.Start();
        }

        private void StartBatch(string action)
        {
            int[] selected = productList.Selected();
            if (selected.Length == 0)
            {
                SetStatus("请选择产品", "请先勾选需要检查、下载或更新的产品。", 0, false); return;
            }
            StartWork(delegate(CancellationToken token) {
                SetStatus("任务进行中", "各产品独立检查和并行下载，结果显示在列表中。", 0, true);
                var batch = new BatchUpdater(log, productList.SetResult, AskProductInUse);
                batch.Run(action, selected, cleanupRequested, false, token);
                SetStatus(batch.HadFailures ? "部分任务失败" : "任务结束", "请查看各产品状态和运行日志。", 0, false);
            });
        }

        private void StartSelectedInstall()
        {
            int[] selected = productList.Selected();
            if (selected.Length != 1 || selected[0] == 3)
            {
                SetStatus("请选择产品", "安装本地包时请选择一个 Codex 或 Claude 产品；Bitwarden 请使用一键更新。", 0, false); return;
            }
            if (selected[0] == 0) StartWork(InstallPackage);
            else if (selected[0] == 1) StartWork(InstallOfficialOnly);
            else StartWork(InstallClaudeStoreOnly);
        }

        private void CheckForUpdate(CancellationToken token)
        {
            SetStatus("检查中", "正在读取本机与微软官方最新版本…", 0, true);
            InstalledPackage installed = AppxInstaller.GetInstalled(log);
            latest = StoreApi.FindLatestPackage(log, token);
            string installedText = installed == null ? "本机：未安装" : "本机：" + installed.Version;
            Ui(delegate
            {
                SetVersions(0, installedText, "最新：" + latest.VersionText);
            });
            bool current = installed != null && latest.Version != null && installed.Version >= latest.Version;
            SetStatus(current ? "已是最新" : "可更新", current
                ? "无需下载。" : "可更新到 " + latest.VersionText + "（" + latest.SizeText + "）。", 0, false);
            log.Success(current ? "Codex 已是最新版本。" : "已找到官方 MSIX 更新包：" + latest.FileName);
        }

        private void UpdateCodex(CancellationToken token)
        {
            CheckForUpdate(token);
            InstalledPackage installed = AppxInstaller.GetInstalled(log);
            if (installed != null && latest != null && installed.Version >= latest.Version) return;
            DownloadPackage(token);
            InstallPackage(token);
        }

        private void DownloadPackage(CancellationToken token)
        {
            EnsureLatest(token);
            StoreApi.PrepareDownload(latest, log, token);
            packagePath = latest.LocalPath(Paths.PackageDir);
            if (File.Exists(packagePath) && Downloader.LooksLikeMsix(packagePath) &&
                (latest.SizeBytes <= 0 || new FileInfo(packagePath).Length == latest.SizeBytes))
            {
                SetStatus("已下载", "桌面已有完整安装包。", 100, false);
                log.Success("复用桌面已有安装包：" + packagePath);
                return;
            }

            Downloader.EnsureDiskSpace(Paths.PackageDir, latest.SizeBytes,
                delegate (string message) { log.Warn(message); });
            SetStatus("下载中", "正在下载到桌面：" + latest.FileName, 0, false);
            Downloader downloader = new Downloader(
                delegate (string message) { log.Info(message); },
                delegate (Downloader.Progress progressInfo)
                {
                    int percent = progressInfo.Total <= 0 ? 0 : (int)Math.Round(
                        progressInfo.Downloaded * 100d / progressInfo.Total);
                    SetStatus("下载中", percent + "% · " + Fmt.Size(progressInfo.Downloaded) +
                        " / " + Fmt.Size(progressInfo.Total), percent, false);
                }, token);
            bool existedBefore = File.Exists(packagePath);
            downloader.Download(latest.Url, packagePath, latest.SizeBytes,
                latest.DigestBase64, latest.DigestAlgorithm);
            if (!existedBefore) packageCleanup.Track(packagePath);
            SetStatus("已下载", "安装包已保存到桌面。", 100, false);
            log.Success("下载完成并已通过摘要校验：" + packagePath);
        }

        private void DownloadAndInstallBitwarden(CancellationToken token)
        {
            string destination = downloadBitwarden(token);
            token.ThrowIfCancellationRequested();
            SetStatus("安装 Bitwarden", "下载校验已完成，正在调用 Windows 安装服务…", 0, true);
            bool deferred = installBitwarden(destination, token);
            CleanupInstalledPackage(destination, deferred);
            SetStatus(deferred ? "Bitwarden 待切换" : "Bitwarden 已安装", deferred
                ? "新版本已就绪，退出 Bitwarden 后会自动生效。"
                : "Bitwarden 安装完成。", 100, false);
        }

        private string DownloadBitwardenPackage(CancellationToken token)
        {
            return DownloadStorePackage(token, "Bitwarden", StoreApi.FindLatestBitwardenPackage);
        }

        private void DownloadAndInstallClaude(CancellationToken token)
        {
            string destination = downloadClaude(token);
            claudePackagePath = destination;
            token.ThrowIfCancellationRequested();
            SetStatus("安装 Claude", "下载校验已完成，正在调用 Windows 安装服务…", 0, true);
            bool deferred = installClaude(destination, token);
            CleanupInstalledPackage(destination, deferred);
            SetStatus(deferred ? "Claude 待切换" : "Claude 已安装", deferred
                ? "新版本已就绪，退出 Claude 后会自动生效。" : "Claude 安装完成。", 100, false);
        }

        private void CheckOfficialClaude(CancellationToken token)
        {
            token.ThrowIfCancellationRequested();
            SetStatus("检查中", "正在读取已安装版本及官网最新版本…", 0, true);
            InstalledPackage installed = WinRtAppx.FindInstalled("Claude_pzs8sxrjxfjjc");
            string arch = StoreApi.LocalArchitecture();
            if (arch != "x64" && arch != "arm64") throw new NotSupportedException("Claude 官网版仅提供 x64 和 ARM64 安装包。");
            var probe = new Downloader(delegate(string ignored) { }, delegate(Downloader.Progress ignored) { }, token);
            var info = probe.Probe("https://claude.ai/api/desktop/win32/" + arch + "/msix/latest/redirect");
            token.ThrowIfCancellationRequested();
            Uri destination;
            string latestVersion = null;
            if (Uri.TryCreate(info.FinalUrl, UriKind.Absolute, out destination) &&
                destination.Scheme == Uri.UriSchemeHttps && destination.Host.Equals("downloads.claude.ai", StringComparison.OrdinalIgnoreCase))
            {
                var match = System.Text.RegularExpressions.Regex.Match(destination.AbsolutePath,
                    "^/releases/win32/" + arch + "/([0-9]+(?:\\.[0-9]+){2,3})/");
                if (match.Success) latestVersion = match.Groups[1].Value;
            }
            string latestText = latestVersion == null ? "最新：待下载后验证" : "最新：" + latestVersion + "（待验证）";
            Ui(delegate { SetVersions(1, installed == null ? "本机：未安装" : "本机：" + installed.Version, latestText); });
            SetStatus("已检查", latestVersion == null ? "官网未提供可识别的版本号；下载后将验证签名。" :
                "官网提供版本 " + latestVersion + "；完整安装包下载后会验证签名与身份。", 0, false);
        }

        private void DownloadOfficialOnly(CancellationToken token)
        {
            claudePackagePath = downloadClaude(token);
            token.ThrowIfCancellationRequested();
            SetStatus("已下载", "官网完整安装包已保存并通过签名与身份验证。", 100, false);
        }

        private void InstallOfficialOnly(CancellationToken token)
        {
            if (String.IsNullOrWhiteSpace(claudePackagePath) || !File.Exists(claudePackagePath))
                claudePackagePath = ChoosePackage("选择 Claude 官网版安装包");
            if (String.IsNullOrWhiteSpace(claudePackagePath)) throw new OperationCanceledException();
            ClaudeOfficialPackage.Verify(claudePackagePath, StoreApi.LocalArchitecture(), token);
            token.ThrowIfCancellationRequested();
            bool deferred = installClaude(claudePackagePath, token);
            CleanupInstalledPackage(claudePackagePath, deferred);
            SetStatus(deferred ? "Claude 待切换" : "Claude 已安装", deferred ? "退出 Claude 后自动生效。" : "Claude 安装完成。", 100, false);
        }

        private void CheckClaudeStore(CancellationToken token)
        {
            SetStatus("检查中", "正在查询微软商店版本…", 0, true);
            InstalledPackage installed = WinRtAppx.FindInstalled(ClaudeProduct.PackageFamilyName);
            PackageInfo latestStore = StoreApi.FindLatestClaudePackage(log, token);
            Ui(delegate { SetVersions(2, installed == null ? "本机：未安装" : "本机：" + installed.Version, "最新：" + latestStore.VersionText); });
            SetStatus("已检查", "商店版最新版本：" + latestStore.VersionText + "。", 0, false);
        }

        private void DownloadClaudeStoreOnly(CancellationToken token)
        {
            storePackagePath = null; storePackage = null;
            string path = DownloadStorePackage(token, "Claude 商店版", StoreApi.FindLatestClaudePackage,
                delegate(PackageInfo selected) { storePackage = selected; });
            token.ThrowIfCancellationRequested(); storePackagePath = path;
            SetStatus("已下载", "商店版安装包已保存并通过摘要校验。", 100, false);
        }

        private void InstallClaudeStoreOnly(CancellationToken token)
        {
            EnsureNoOfficialClaude();
            if (String.IsNullOrWhiteSpace(storePackagePath) || !File.Exists(storePackagePath))
                storePackagePath = ChoosePackage("选择 Claude 商店版安装包");
            if (String.IsNullOrWhiteSpace(storePackagePath)) throw new OperationCanceledException();
            if (storePackage == null) storePackage = StoreApi.FindLatestClaudePackage(log, token);
            if (String.IsNullOrWhiteSpace(storePackage.DigestBase64) ||
                !(String.Equals(storePackage.DigestAlgorithm, "SHA1", StringComparison.OrdinalIgnoreCase) ||
                  String.Equals(storePackage.DigestAlgorithm, "SHA256", StringComparison.OrdinalIgnoreCase)))
                throw new InvalidDataException("商店版官方摘要不可用，已停止安装。");
            if ((storePackage.SizeBytes > 0 && new FileInfo(storePackagePath).Length != storePackage.SizeBytes) ||
                !String.Equals(Downloader.ComputeDigestBase64(storePackagePath, storePackage.DigestAlgorithm), storePackage.DigestBase64, StringComparison.Ordinal))
                throw new InvalidDataException("商店版安装包摘要不匹配，已停止安装。");
            token.ThrowIfCancellationRequested(); EnsureNoOfficialClaude();
            bool deferred = AppxInstaller.Install(storePackagePath, log,
                delegate(int percent) { SetStatus("安装 Claude 商店版", "正在安装 " + percent + "%", percent, false); },
                delegate { return AskProductInUse("Claude 商店版"); }, token, "Claude 商店版");
            CleanupInstalledPackage(storePackagePath, deferred);
            SetStatus(deferred ? "商店版待切换" : "商店版已安装", deferred ? "退出 Claude 后自动生效。" : "Claude 商店版安装完成。", 100, false);
        }

        private string ChoosePackage(string title)
        {
            return (string)Invoke(new Func<string>(delegate {
                using (var dialog = new OpenFileDialog { Title = title, InitialDirectory = Paths.PackageDir,
                    Filter = "MSIX 安装包|*.msix;*.msixbundle|所有文件|*.*", CheckFileExists = true })
                    return dialog.ShowDialog(this) == DialogResult.OK ? dialog.FileName : null;
            }));
        }

        private string DownloadOfficialClaude(CancellationToken token)
        {
            if (WinRtAppx.FindInstalled(ClaudeProduct.PackageFamilyName) != null)
                throw new InvalidOperationException("检测到 Claude 商店版。为避免并存，请继续使用商店版入口。");
            string arch = StoreApi.LocalArchitecture();
            if (arch != "x64" && arch != "arm64") throw new NotSupportedException("Claude 官网版仅提供 x64 和 ARM64 安装包。");
            string url = "https://claude.ai/api/desktop/win32/" + arch + "/msix/latest/redirect";
            string destination = Path.Combine(Paths.PackageDir, "Claude-official-" + DateTime.UtcNow.ToString("yyyyMMdd-HHmmss") + "-" + Guid.NewGuid().ToString("N").Substring(0, 8) + ".msix");
            SetStatus("下载 Claude", "正在下载 Anthropic 官方完整安装包…", 0, true);
            var downloader = new Downloader(delegate(string message) { log.Info(message); }, delegate(Downloader.Progress current) {
                int percent = current.Total <= 0 ? 0 : (int)Math.Round(current.Downloaded * 100d / current.Total);
                SetStatus("下载 Claude", percent + "% · " + Fmt.Size(current.Downloaded) + " / " + Fmt.Size(current.Total), percent, current.Total <= 0);
            }, token, 4L * 1024 * 1024);
            downloader.Download(url, destination, 0, null, null);
            SetStatus("验证 Claude", "正在验证 Windows 数字签名及官网版包身份…", 0, true);
            string version = ClaudeOfficialPackage.Verify(destination, arch, token);
            packageCleanup.Track(destination);
            log.Success("Claude 官网版 " + version + " 已下载并通过签名及身份校验。");
            return destination;
        }

        private bool InstallClaudePackage(string destination, CancellationToken token)
        {
            return AppxInstaller.Install(destination, log,
                delegate(int percent) { SetStatus("安装 Claude", "正在安装 " + percent + "%", percent, false); },
                delegate { return AskProductInUse("Claude 官网版"); }, token, "Claude");
        }

        private void DownloadAndInstallClaudeStore(CancellationToken token)
        {
            EnsureNoOfficialClaude();
            string destination = DownloadStorePackage(token, "Claude 商店版", StoreApi.FindLatestClaudePackage);
            token.ThrowIfCancellationRequested();
            EnsureNoOfficialClaude();
            SetStatus("安装 Claude 商店版", "下载校验已完成，正在调用 Windows 安装服务…", 0, true);
            bool deferred = AppxInstaller.Install(destination, log,
                delegate(int percent) { SetStatus("安装 Claude 商店版", "正在安装 " + percent + "%", percent, false); },
                delegate { return AskProductInUse("Claude 商店版"); }, token, "Claude 商店版");
            CleanupInstalledPackage(destination, deferred);
            SetStatus(deferred ? "商店版待切换" : "商店版已安装", deferred ? "退出 Claude 后自动生效。" : "Claude 商店版安装完成。", 100, false);
        }

        private static void EnsureNoOfficialClaude()
        {
            if (WinRtAppx.FindInstalled("Claude_pzs8sxrjxfjjc") != null)
                throw new InvalidOperationException("检测到 Claude 官网版。为避免并存，请继续使用官网版入口。");
        }

        private string DownloadStorePackage(CancellationToken token, string product,
            Func<Logger, CancellationToken, PackageInfo> findPackage)
        {
            return DownloadStorePackage(token, product, findPackage, null);
        }

        private string DownloadStorePackage(CancellationToken token, string product,
            Func<Logger, CancellationToken, PackageInfo> findPackage, Action<PackageInfo> selected)
        {
            SetStatus(product, "正在查询 " + product + " 官方商店安装包…", 0, true);
            PackageInfo package = findPackage(log, token);
            if (selected != null) selected(package);
            if (String.IsNullOrWhiteSpace(package.DigestBase64) ||
                !(String.Equals(package.DigestAlgorithm, "SHA1", StringComparison.OrdinalIgnoreCase) ||
                  String.Equals(package.DigestAlgorithm, "SHA256", StringComparison.OrdinalIgnoreCase)))
                throw new InvalidDataException("官方安装包缺少可验证的摘要，已停止自动安装。");
            log.Info(product + "：" + package.FileName + "（" + package.SizeText + "）。");
            StoreApi.PrepareDownload(package, log, token);
            string destination = package.LocalPath(Paths.PackageDir);
            Downloader.EnsureDiskSpace(Paths.PackageDir, package.SizeBytes,
                delegate(string message) { log.Warn(message); });
            SetStatus("下载 " + product, "正在下载到桌面：" + package.FileName, 0, false);
            var downloader = new Downloader(delegate(string message) { log.Info(message); },
                delegate(Downloader.Progress current)
                {
                    int percent = current.Total <= 0 ? 0 : (int)Math.Round(current.Downloaded * 100d / current.Total);
                    SetStatus("下载 " + product, percent + "% · " + Fmt.Size(current.Downloaded) +
                        " / " + Fmt.Size(current.Total), percent, false);
                }, token);
            bool existedBefore = File.Exists(destination);
            downloader.Download(package.Url, destination, package.SizeBytes, package.DigestBase64, package.DigestAlgorithm);
            if (!existedBefore) packageCleanup.Track(destination);
            log.Success(product + " 已下载并通过摘要校验：" + destination);
            return destination;
        }

        private bool InstallBitwardenPackage(string destination, CancellationToken token)
        {
            return AppxInstaller.Install(destination, log,
                delegate(int percent) { SetStatus("安装 Bitwarden", "正在安装 " + percent + "%", percent, false); },
                delegate { return AskProductInUse("Bitwarden"); }, token, "Bitwarden");
        }

        private void InstallPackage(CancellationToken token)
        {
            if (String.IsNullOrWhiteSpace(packagePath) || !File.Exists(packagePath))
                packagePath = FindDesktopPackage();
            if (String.IsNullOrWhiteSpace(packagePath))
                throw new FileNotFoundException("桌面没有可安装的 Codex MSIX 包，请先选择“仅下载”。");

            SetStatus("安装中", "正在调用 Windows MSIX 部署服务…", 0, true);
            bool deferred = AppxInstaller.Install(packagePath, log,
                delegate (int percent) { SetStatus("安装中", "正在安装 " + percent + "%", percent, false); },
                AskInUseDecision, token);
            CleanupInstalledPackage(packagePath, deferred);
            SetStatus(deferred ? "等待生效" : "安装完成", deferred
                ? "完全退出 Codex 后会自动切换到新版本。"
                : "Codex 已完成更新。", 100, false);
        }

        private void EnsureLatest(CancellationToken token)
        {
            if (latest == null) CheckForUpdate(token);
            if (latest == null) throw new InvalidOperationException("未能获取最新安装包信息。");
        }

        private string FindDesktopPackage()
        {
            string best = null;
            DateTime bestTime = DateTime.MinValue;
            foreach (string file in Directory.GetFiles(Paths.PackageDir, "OpenAI.Codex*"))
            {
                string extension = Path.GetExtension(file).ToLowerInvariant();
                if ((extension == ".msix" || extension == ".msixbundle") &&
                    Downloader.LooksLikeMsix(file) && File.GetLastWriteTimeUtc(file) > bestTime)
                {
                    best = file;
                    bestTime = File.GetLastWriteTimeUtc(file);
                }
            }
            return best;
        }

        private InUseDecision AskInUseDecision()
        {
            return AskProductInUse("Codex");
        }

        private InUseDecision AskProductInUse(string product)
        {
            if (IsDisposed) return InUseDecision.Abort;
            if (InvokeRequired) return (InUseDecision)Invoke(new Func<string, InUseDecision>(AskProductInUse), product);
            DialogResult answer = MessageBox.Show(this,
                product + " 正在运行，无法直接安装。\n\n【是】关闭应用并立即更新（未保存内容可能丢失）\n" +
                "【否】等完全退出应用后再生效\n【取消】放弃本次安装",
                "是否强制更新", MessageBoxButtons.YesNoCancel, MessageBoxIcon.Warning,
                MessageBoxDefaultButton.Button2);
            if (answer == DialogResult.Yes) return InUseDecision.ForceShutdown;
            return answer == DialogResult.No ? InUseDecision.DeferToNextExit : InUseDecision.Abort;
        }

        private void SetBusy(bool value)
        {
            busy = value;
            Ui(delegate
            {
                checkButton.Enabled = !value;
                updateButton.Enabled = !value;
                downloadButton.Enabled = !value;
                bitwardenButton.Enabled = !value;
                claudeButton.Enabled = !value;
                claudeStoreButton.Enabled = !value;
                claudeStoreInstallButton.Enabled = !value;
                cleanupCheckbox.Enabled = !value;
                proxyCheckbox.Enabled = !value;
                claudeCheckButton.Enabled = !value; claudeDownloadButton.Enabled = !value; claudeInstallButton.Enabled = !value;
                storeCheckButton.Enabled = !value; storeDownloadButton.Enabled = !value; storeInstallButton.Enabled = !value;
                installButton.Enabled = !value;
                moreButton.Enabled = !value;
                productList.Enabled = !value;
            });
        }

        private void SetStatus(string state, string detail, int percent, bool indeterminate)
        {
            int target = busy ? workTab : displayedTab;
            Ui(delegate
            {
                tabStatus[target][0] = state;
                tabStatus[target][3] = detail;
                tabIndeterminate[target] = indeterminate;
                if (!indeterminate) tabProgress[target] = Math.Max(progress.Minimum, Math.Min(progress.Maximum, percent));
                if (target != displayedTab) return;
                stateLabel.Text = state;
                detailLabel.Text = detail;
                detailToolTip.SetToolTip(detailLabel, detail);
                progress.Style = indeterminate ? ProgressBarStyle.Marquee : ProgressBarStyle.Continuous;
                if (!indeterminate) progress.Value = tabProgress[target];
            });
        }

        private void SetVersions(int tab, string installed, string latestText)
        {
            tabStatus[tab][1] = installed; tabStatus[tab][2] = latestText;
            if (displayedTab == tab) { installedLabel.Text = installed; latestLabel.Text = latestText; }
        }

        private void CleanupInstalledPackage(string path, bool deferred)
        {
            if (packageCleanup.DeleteIfEligible(cleanupRequested, deferred, path))
                log.Info("安装成功，已删除本次下载的安装包。");
            else if (cleanupRequested && deferred)
                log.Info("更新尚待生效，保留安装包。");
            else if (cleanupRequested)
                log.Info("安装包已保留：不是本次新下载、文件已变化或无法删除。");
        }

        private void OnLogAppended(LogEntry entry)
        {
            Ui(delegate
            {
                string line = "[" + entry.Time.ToString("HH:mm:ss") + "] " + entry.Message;
                logBox.AppendText(line + Environment.NewLine);
            });
        }

        private void ApplyButtonTheme(Button button, bool primary)
        {
            if (button == null) return;
            button.BackColor = primary ? accent : controlFill;
            button.ForeColor = primary ? Color.White : ink;
            button.FlatAppearance.BorderColor = primary ? accent : controlBorder;
            button.FlatAppearance.MouseOverBackColor = primary ? BlendSurface(accent, Color.Black, 24) : selectedFill;
            button.FlatAppearance.MouseDownBackColor = primary ? BlendSurface(accent, Color.Black, 40) : selectedFill;
        }

        private void ApplyCloseButtonTheme()
        {
            closeButton.BackColor = surfaceTop;
            closeButton.ForeColor = ink;
            closeButton.FlatAppearance.BorderSize = 0;
            closeButton.FlatAppearance.BorderColor = surfaceTop;
            closeButton.FlatAppearance.MouseOverBackColor = IsLightSurface
                ? Color.FromArgb(255, 235, 239, 243)
                : BlendSurface(surfaceTop, Color.White, 36);
            closeButton.FlatAppearance.MouseDownBackColor = IsLightSurface
                ? Color.FromArgb(255, 221, 228, 235)
                : BlendSurface(surfaceTop, Color.White, 64);
        }

        private static Color BlendSurface(Color surface, Color overlay, int overlayAlpha)
        {
            int alpha = Math.Max(0, Math.Min(255, overlayAlpha));
            int inverse = 255 - alpha;
            return Color.FromArgb(255,
                (surface.R * inverse + overlay.R * alpha) / 255,
                (surface.G * inverse + overlay.G * alpha) / 255,
                (surface.B * inverse + overlay.B * alpha) / 255);
        }

        private Label CreateLabel(string text, float size, FontStyle style, bool autoSize)
        {
            Label label = new Label();
            label.Text = text;
            label.Font = UiRendering.CreateTextFont(UiRendering.PreferredFontName, size, style);
            label.BackColor = Color.Transparent;
            label.AutoSize = autoSize;
            label.AutoEllipsis = !autoSize;
            if (!autoSize)
            {
                label.Dock = DockStyle.Fill;
                label.MinimumSize = new Size(0, 22);
            }
            label.TextAlign = ContentAlignment.MiddleLeft;
            return label;
        }

        private Button CreateButton(string text, bool primary)
        {
            Button button = new Button();
            button.Text = text;
            button.Font = UiRendering.CreateTextFont(UiRendering.PreferredFontName, 8.5f, FontStyle.Regular);
            button.AutoSize = false;
            button.MinimumSize = Size.Empty;
            button.Padding = new Padding(3, 3, 3, 3);
            button.Margin = Padding.Empty;
            button.Dock = DockStyle.Fill;
            button.FlatStyle = FlatStyle.Flat;
            button.FlatAppearance.BorderSize = 1;
            button.Cursor = Cursors.Hand;
            button.AccessibleName = text;
            ApplyButtonTheme(button, primary);
            return button;
        }

        private Button CreateCloseButton()
        {
            CodexIconButton button = new CodexIconButton();
            button.FlatStyle = FlatStyle.Flat;
            button.FlatAppearance.BorderSize = 0;
            button.Cursor = Cursors.Hand;
            button.TabStop = true;
            button.AccessibleName = "关闭更新面板";
            return button;
        }

        private void Ui(Action action)
        {
            if (IsDisposed || Disposing) return;
            try
            {
                if (InvokeRequired) BeginInvoke(action);
                else action();
            }
            catch (ObjectDisposedException) { }
            catch (InvalidOperationException) { }
        }

        private static string FirstLine(string text)
        {
            if (String.IsNullOrWhiteSpace(text)) return "未知错误。";
            int newline = text.IndexOf('\n');
            return newline < 0 ? text : text.Substring(0, newline).Trim();
        }

        private static GraphicsPath RoundedRectangle(Rectangle rectangle, int radius)
        {
            GraphicsPath path = new GraphicsPath();
            int diameter = Math.Max(1, radius * 2);
            Rectangle arc = new Rectangle(rectangle.Location, new Size(diameter, diameter));
            path.AddArc(arc, 180, 90);
            arc.X = rectangle.Right - diameter;
            path.AddArc(arc, 270, 90);
            arc.Y = rectangle.Bottom - diameter;
            path.AddArc(arc, 0, 90);
            arc.X = rectangle.Left;
            path.AddArc(arc, 90, 90);
            path.CloseFigure();
            return path;
        }
    }

    internal sealed class CodexIconButton : Button
    {
        protected override void OnPaint(PaintEventArgs e)
        {
            base.OnPaint(e);
            e.Graphics.SmoothingMode = SmoothingMode.AntiAlias;
            int radius = Math.Max(4, Math.Min(7, Math.Min(Width, Height) / 4));
            int centerX = Width / 2;
            int centerY = Height / 2;
            using (Pen pen = new Pen(ForeColor, 1.6f))
            {
                pen.StartCap = LineCap.Round;
                pen.EndCap = LineCap.Round;
                e.Graphics.DrawLine(pen, centerX - radius, centerY - radius,
                    centerX + radius, centerY + radius);
                e.Graphics.DrawLine(pen, centerX + radius, centerY - radius,
                    centerX - radius, centerY + radius);
            }
        }
    }
}
