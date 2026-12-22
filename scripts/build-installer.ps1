# Build official release of BT-Native and package:
# 1. dist\BT-Native-Setup-v<Version>-x64.exe  (Standalone Windows GUI & Silent Installer + Uninstaller)
# 2. dist\BT-Native-Portable-v<Version>-x64.zip (Green Portable Archive)

param(
    [string]$Toolchain = "+stable-x86_64-pc-windows-gnullvm",
    [string]$Version = "0.1.0",
    [switch]$SkipCargoBuild
)

$ErrorActionPreference = "Stop"
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
Set-Location $RepoRoot

$DistDir = Join-Path $RepoRoot "dist"
$StageDir = Join-Path $DistDir "_stage"
$IconPath = Join-Path $RepoRoot "assets\icon\app.ico"

New-Item -ItemType Directory -Force -Path $DistDir | Out-Null
if (Test-Path $StageDir) { Remove-Item -Recurse -Force $StageDir }
New-Item -ItemType Directory -Force -Path $StageDir | Out-Null

if (-not $SkipCargoBuild) {
    Write-Host "[1/4] Building LTO-optimized release binary (bt-app.exe)..." -ForegroundColor Cyan
    & cargo $Toolchain build --release -p bt-app
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build --release failed with exit code $LASTEXITCODE"
    }
}

$ReleaseDir = Join-Path $RepoRoot "target\release"
$AppExe = Join-Path $ReleaseDir "bt-app.exe"
$WebViewDll = Join-Path $ReleaseDir "WebView2Loader.dll"

if (-not (Test-Path $AppExe)) {
    throw "Release binary not found at $AppExe"
}

Write-Host "[2/4] Staging release payload & building Uninstaller..." -ForegroundColor Cyan
$PayloadDir = Join-Path $StageDir "payload"
New-Item -ItemType Directory -Force -Path $PayloadDir | Out-Null
Copy-Item $AppExe (Join-Path $PayloadDir "BT-Native.exe") -Force
if (Test-Path $WebViewDll) {
    Copy-Item $WebViewDll (Join-Path $PayloadDir "WebView2Loader.dll") -Force
}
if (Test-Path $IconPath) {
    Copy-Item $IconPath (Join-Path $PayloadDir "app.ico") -Force
}

$ReadmeText = @"
BT-Native v$Version (x64)
=========================================================
原生 GPU 硬件加速多机 SSH 终端 · SFTP · 宝塔面板工作台

包含文件:
- BT-Native.exe       主程序 (Direct3D 11 GPU 渲染)
- WebView2Loader.dll  内嵌宝塔面板 WebView2 加载器
- uninstall.exe       卸载程序 (安装版自动生成)

默认本地加密数据库与配置目录:
%APPDATA%\bt-native\bt-client\data\
"@
Set-Content -Path (Join-Path $PayloadDir "README.txt") -Value $ReadmeText -Encoding UTF8

# Locate built-in .NET Framework x64 C# compiler (preinstalled on all Windows 10/11 systems)
$CscExe = "C:\Windows\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
if (-not (Test-Path $CscExe)) {
    throw "Could not find csc.exe at $CscExe"
}

# Compile standalone Uninstall.exe
$UninstallCs = Join-Path $StageDir "Uninstall.cs"
$UninstallExe = Join-Path $PayloadDir "uninstall.exe"

$UninstallCode = @'
using System;
using System.Diagnostics;
using System.IO;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Windows.Forms;
using Microsoft.Win32;

[assembly: AssemblyTitle("BT-Native Uninstaller")]
[assembly: AssemblyProduct("BT-Native")]
[assembly: AssemblyVersion("0.1.0.0")]

static class Program {
    [DllImport("user32.dll")]
    private static extern bool SetProcessDPIAware();

    private const string UninstallRegKey = @"Software\Microsoft\Windows\CurrentVersion\Uninstall\BT-Native";

    [STAThread]
    static int Main(string[] args) {
        try { SetProcessDPIAware(); } catch { }
        Application.EnableVisualStyles();
        Application.SetCompatibleTextRenderingDefault(false);

        bool silent = false;
        foreach (string a in args) {
            if (string.Equals(a, "/S", StringComparison.OrdinalIgnoreCase) ||
                string.Equals(a, "--silent", StringComparison.OrdinalIgnoreCase)) {
                silent = true;
            }
        }

        string appDir = Path.GetDirectoryName(Assembly.GetExecutingAssembly().Location);
        if (!silent) {
            DialogResult dr = MessageBox.Show(
                "确定要从您的电脑卸载 BT-Native 吗？\n\n（注：您在 %APPDATA%\\bt-native\\bt-client\\data 中的主机与面板加密数据将予以保留，不会误删。）",
                "BT-Native 卸载向导",
                MessageBoxButtons.YesNo,
                MessageBoxIcon.Question
            );
            if (dr != DialogResult.Yes) return 0;
        }

        try {
            foreach (Process p in Process.GetProcessesByName("BT-Native")) {
                try { p.Kill(); p.WaitForExit(3000); } catch { }
            }
            foreach (Process p in Process.GetProcessesByName("bt-app")) {
                try { p.Kill(); p.WaitForExit(3000); } catch { }
            }

            string desktopLnk = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory), "BT-Native.lnk");
            if (File.Exists(desktopLnk)) File.Delete(desktopLnk);

            string startMenuDir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Programs), "BT-Native");
            if (Directory.Exists(startMenuDir)) Directory.Delete(startMenuDir, true);

            Registry.CurrentUser.DeleteSubKeyTree(UninstallRegKey, false);

            // Schedule self-deletion of install directory after uninstaller exits
            string cmdArgs = string.Format("/C ping 127.0.0.1 -n 2 > nul & rmdir /S /Q \"{0}\"", appDir);
            ProcessStartInfo psi = new ProcessStartInfo("cmd.exe", cmdArgs);
            psi.CreateNoWindow = true;
            psi.UseShellExecute = false;
            Process.Start(psi);

            if (!silent) {
                MessageBox.Show("BT-Native 已成功卸载。", "卸载完成", MessageBoxButtons.OK, MessageBoxIcon.Information);
            }
            return 0;
        } catch (Exception ex) {
            if (!silent) {
                MessageBox.Show("卸载过程中出现错误:\n" + ex.Message, "BT-Native 卸载", MessageBoxButtons.OK, MessageBoxIcon.Error);
            }
            return 1;
        }
    }
}
'@
Set-Content -Path $UninstallCs -Value $UninstallCode -Encoding UTF8

$uninstArgs = @(
    "/nologo",
    "/target:winexe",
    "/platform:x64",
    "/optimize+",
    "/out:$UninstallExe",
    "/r:System.dll",
    "/r:System.Windows.Forms.dll"
)
if (Test-Path $IconPath) {
    $uninstArgs += "/win32icon:$IconPath"
}
$uninstArgs += $UninstallCs
& $CscExe @uninstArgs
if ($LASTEXITCODE -ne 0) {
    throw "Failed to compile uninstall.exe"
}

Write-Host "[3/4] Creating Portable ZIP & Embedded Installer Payload..." -ForegroundColor Cyan
Add-Type -AssemblyName System.IO.Compression.FileSystem

$PortableZip = Join-Path $DistDir "BT-Native-Portable-v$Version-x64.zip"
if (Test-Path $PortableZip) { Remove-Item -Force $PortableZip }
[System.IO.Compression.ZipFile]::CreateFromDirectory($PayloadDir, $PortableZip, [System.IO.Compression.CompressionLevel]::Optimal, $false)

$PayloadZip = Join-Path $StageDir "payload.zip"
Copy-Item $PortableZip $PayloadZip -Force

Write-Host "[4/4] Compiling standalone Windows Setup Wizard (BT-Native-Setup-v$Version-x64.exe)..." -ForegroundColor Cyan
$SetupCs = Join-Path $StageDir "Setup.cs"
$SetupExe = Join-Path $DistDir "BT-Native-Setup-v$Version-x64.exe"
if (Test-Path $SetupExe) { Remove-Item -Force $SetupExe }

$SetupCode = @"
using System;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.IO.Compression;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows.Forms;
using Microsoft.Win32;

[assembly: AssemblyTitle("BT-Native Setup")]
[assembly: AssemblyDescription("BT-Native Official Installer (x64)")]
[assembly: AssemblyCompany("BT-Native Project")]
[assembly: AssemblyProduct("BT-Native")]
[assembly: AssemblyVersion("$Version.0")]
[assembly: AssemblyFileVersion("$Version.0")]

static class SetupEngine {
    public const string AppName = "BT-Native";
    public const string AppVersion = "$Version";
    public const string ExeName = "BT-Native.exe";
    public const string UninstallRegKey = @"Software\Microsoft\Windows\CurrentVersion\Uninstall\BT-Native";

    public static void PerformInstall(
        string targetDir,
        bool createDesktopShortcut,
        bool createStartMenuShortcut,
        Action<int, string> onProgress
    ) {
        onProgress(8, "正在检查运行中的旧版本进程...");
        foreach (string procName in new[] { "BT-Native", "bt-app" }) {
            foreach (Process p in Process.GetProcessesByName(procName)) {
                try { p.Kill(); p.WaitForExit(3000); } catch { }
            }
        }

        onProgress(18, "正在创建安装目录: " + targetDir);
        Directory.CreateDirectory(targetDir);

        onProgress(32, "正在释放主程序与运行库组件...");
        Assembly asm = Assembly.GetExecutingAssembly();
        using (Stream resStream = asm.GetManifestResourceStream("BTNative.Payload.zip")) {
            if (resStream == null) {
                throw new InvalidOperationException("安装包内嵌载荷缺失 (BTNative.Payload.zip)。");
            }
            using (ZipArchive archive = new ZipArchive(resStream, ZipArchiveMode.Read)) {
                int total = Math.Max(1, archive.Entries.Count);
                int idx = 0;
                foreach (ZipArchiveEntry entry in archive.Entries) {
                    idx++;
                    string destPath = Path.Combine(targetDir, entry.FullName);
                    string parent = Path.GetDirectoryName(destPath);
                    if (!string.IsNullOrEmpty(parent)) {
                        Directory.CreateDirectory(parent);
                    }
                    if (!string.IsNullOrEmpty(entry.Name)) {
                        using (Stream inS = entry.Open())
                        using (FileStream outS = new FileStream(destPath, FileMode.Create, FileAccess.Write, FileShare.None)) {
                            inS.CopyTo(outS);
                        }
                    }
                    int pct = 32 + (int)((idx * 45.0) / total);
                    onProgress(pct, "已写入: " + entry.FullName);
                }
            }
        }

        string installedExe = Path.Combine(targetDir, ExeName);
        string uninstallExe = Path.Combine(targetDir, "uninstall.exe");

        if (createDesktopShortcut) {
            onProgress(82, "正在创建桌面快捷方式...");
            string desktopLnk = Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory),
                "BT-Native.lnk"
            );
            CreateShortcut(desktopLnk, installedExe, targetDir, "BT-Native 多机 SSH 终端与宝塔面板工作台");
        }

        if (createStartMenuShortcut) {
            onProgress(88, "正在创建开始菜单快捷方式...");
            string smDir = Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.Programs),
                "BT-Native"
            );
            Directory.CreateDirectory(smDir);
            CreateShortcut(
                Path.Combine(smDir, "BT-Native.lnk"),
                installedExe,
                targetDir,
                "BT-Native 多机 SSH 终端与宝塔面板工作台"
            );
            CreateShortcut(
                Path.Combine(smDir, "卸载 BT-Native.lnk"),
                uninstallExe,
                targetDir,
                "卸载 BT-Native"
            );
        }

        onProgress(95, "正在注册 Windows 应用卸载信息...");
        long totalBytes = 0;
        foreach (string f in Directory.GetFiles(targetDir, "*", SearchOption.AllDirectories)) {
            try { totalBytes += new FileInfo(f).Length; } catch { }
        }
        using (RegistryKey key = Registry.CurrentUser.CreateSubKey(UninstallRegKey)) {
            if (key != null) {
                key.SetValue("DisplayName", "BT-Native (多机 SSH 终端与宝塔面板工作台)");
                key.SetValue("DisplayVersion", AppVersion);
                key.SetValue("Publisher", "BT-Native Project");
                key.SetValue("InstallLocation", targetDir);
                key.SetValue("DisplayIcon", installedExe + ",0");
                key.SetValue("UninstallString", "\"" + uninstallExe + "\"");
                key.SetValue("QuietUninstallString", "\"" + uninstallExe + "\" /S");
                key.SetValue("InstallDate", DateTime.Now.ToString("yyyyMMdd"));
                key.SetValue("EstimatedSize", (int)(totalBytes / 1024), RegistryValueKind.DWord);
                key.SetValue("NoModify", 1, RegistryValueKind.DWord);
                key.SetValue("NoRepair", 1, RegistryValueKind.DWord);
            }
        }

        onProgress(100, "安装已完成！");
    }

    private static void CreateShortcut(string lnkPath, string targetPath, string workDir, string description) {
        Type shellType = Type.GetTypeFromProgID("WScript.Shell");
        if (shellType == null) return;
        object shell = Activator.CreateInstance(shellType);
        object shortcut = shellType.InvokeMember("CreateShortcut", BindingFlags.InvokeMethod, null, shell, new object[] { lnkPath });
        Type scType = shortcut.GetType();
        scType.InvokeMember("TargetPath", BindingFlags.SetProperty, null, shortcut, new object[] { targetPath });
        scType.InvokeMember("WorkingDirectory", BindingFlags.SetProperty, null, shortcut, new object[] { workDir });
        scType.InvokeMember("Description", BindingFlags.SetProperty, null, shortcut, new object[] { description });
        scType.InvokeMember("IconLocation", BindingFlags.SetProperty, null, shortcut, new object[] { targetPath + ",0" });
        scType.InvokeMember("Save", BindingFlags.InvokeMethod, null, shortcut, null);
    }
}

sealed class SetupForm : Form {
    private readonly TextBox txtDir;
    private readonly Button btnBrowse;
    private readonly CheckBox chkDesktop;
    private readonly CheckBox chkStartMenu;
    private readonly CheckBox chkLaunch;
    private readonly ProgressBar progressBar;
    private readonly Label lblStatus;
    private readonly Button btnInstall;
    private readonly Button btnCancel;
    private bool installing = false;
    private bool completed = false;

    public SetupForm(string defaultDir) {
        this.Text = "BT-Native v" + SetupEngine.AppVersion + " 安装向导";
        this.StartPosition = FormStartPosition.CenterScreen;
        this.FormBorderStyle = FormBorderStyle.FixedDialog;
        this.MaximizeBox = false;
        this.ClientSize = new Size(560, 390);
        this.BackColor = Color.FromArgb(248, 250, 252);
        this.Font = new Font("Microsoft YaHei UI", 9.5f, FontStyle.Regular);
        try {
            this.Icon = Icon.ExtractAssociatedIcon(Assembly.GetExecutingAssembly().Location);
        } catch { }

        // Top dark Oxide header banner
        Panel header = new Panel();
        header.Dock = DockStyle.Top;
        header.Height = 86;
        header.BackColor = Color.FromArgb(17, 21, 28);

        PictureBox picIcon = new PictureBox();
        picIcon.Bounds = new Rectangle(24, 19, 48, 48);
        picIcon.SizeMode = PictureBoxSizeMode.StretchImage;
        if (this.Icon != null) {
            picIcon.Image = this.Icon.ToBitmap();
        }
        header.Controls.Add(picIcon);

        Label lblTitle = new Label();
        lblTitle.Text = "BT-Native 正式版 v" + SetupEngine.AppVersion + " (64-bit)";
        lblTitle.Font = new Font("Microsoft YaHei UI", 13.0f, FontStyle.Bold);
        lblTitle.ForeColor = Color.FromArgb(241, 245, 249);
        lblTitle.AutoSize = true;
        lblTitle.Location = new Point(86, 18);
        header.Controls.Add(lblTitle);

        Label lblSub = new Label();
        lblSub.Text = "GPU 硬件加速多机 SSH 终端 · SFTP 文件管理 · 宝塔面板工作台";
        lblSub.Font = new Font("Microsoft YaHei UI", 9.0f, FontStyle.Regular);
        lblSub.ForeColor = Color.FromArgb(148, 163, 184);
        lblSub.AutoSize = true;
        lblSub.Location = new Point(88, 48);
        header.Controls.Add(lblSub);
        this.Controls.Add(header);

        // Install directory section
        Label lblDir = new Label();
        lblDir.Text = "目标安装位置:";
        lblDir.Font = new Font("Microsoft YaHei UI", 9.5f, FontStyle.Bold);
        lblDir.ForeColor = Color.FromArgb(30, 41, 59);
        lblDir.AutoSize = true;
        lblDir.Location = new Point(26, 106);
        this.Controls.Add(lblDir);

        txtDir = new TextBox();
        txtDir.Bounds = new Rectangle(28, 132, 412, 28);
        txtDir.Text = defaultDir;
        this.Controls.Add(txtDir);

        btnBrowse = new Button();
        btnBrowse.Text = "浏览...";
        btnBrowse.Bounds = new Rectangle(448, 130, 84, 29);
        btnBrowse.FlatStyle = FlatStyle.System;
        btnBrowse.Click += OnBrowseClick;
        this.Controls.Add(btnBrowse);

        // Options section
        chkDesktop = new CheckBox();
        chkDesktop.Text = "创建桌面快捷方式 (BT-Native)";
        chkDesktop.Checked = true;
        chkDesktop.AutoSize = true;
        chkDesktop.Location = new Point(28, 178);
        this.Controls.Add(chkDesktop);

        chkStartMenu = new CheckBox();
        chkStartMenu.Text = "创建开始菜单程序组与卸载快捷方式";
        chkStartMenu.Checked = true;
        chkStartMenu.AutoSize = true;
        chkStartMenu.Location = new Point(28, 208);
        this.Controls.Add(chkStartMenu);

        chkLaunch = new CheckBox();
        chkLaunch.Text = "安装完成后立即启动 BT-Native";
        chkLaunch.Checked = true;
        chkLaunch.AutoSize = true;
        chkLaunch.Location = new Point(28, 238);
        this.Controls.Add(chkLaunch);

        // Progress & Status
        lblStatus = new Label();
        lblStatus.Text = "准备就绪，点击「立即安装」开始部署。";
        lblStatus.ForeColor = Color.FromArgb(71, 85, 105);
        lblStatus.AutoSize = false;
        lblStatus.Bounds = new Rectangle(28, 276, 504, 20);
        this.Controls.Add(lblStatus);

        progressBar = new ProgressBar();
        progressBar.Bounds = new Rectangle(28, 300, 504, 18);
        progressBar.Minimum = 0;
        progressBar.Maximum = 100;
        progressBar.Value = 0;
        this.Controls.Add(progressBar);

        // Footer buttons
        btnInstall = new Button();
        btnInstall.Text = "立即安装";
        btnInstall.Bounds = new Rectangle(332, 338, 104, 34);
        btnInstall.BackColor = Color.FromArgb(37, 99, 235);
        btnInstall.ForeColor = Color.White;
        btnInstall.FlatStyle = FlatStyle.Flat;
        btnInstall.FlatAppearance.BorderSize = 0;
        btnInstall.Click += OnInstallClick;
        this.Controls.Add(btnInstall);

        btnCancel = new Button();
        btnCancel.Text = "取消";
        btnCancel.Bounds = new Rectangle(444, 338, 88, 34);
        btnCancel.FlatStyle = FlatStyle.System;
        btnCancel.Click += (s, e) => {
            if (!installing) this.Close();
        };
        this.Controls.Add(btnCancel);
    }

    private void OnBrowseClick(object sender, EventArgs e) {
        using (FolderBrowserDialog fbd = new FolderBrowserDialog()) {
            fbd.Description = "选择 BT-Native 安装目录";
            fbd.SelectedPath = txtDir.Text;
            if (fbd.ShowDialog(this) == DialogResult.OK) {
                string chosen = fbd.SelectedPath;
                if (!chosen.EndsWith("BT-Native", StringComparison.OrdinalIgnoreCase)) {
                    chosen = Path.Combine(chosen, "BT-Native");
                }
                txtDir.Text = chosen;
            }
        }
    }

    private void OnInstallClick(object sender, EventArgs e) {
        if (completed) {
            if (chkLaunch.Checked) {
                string exePath = Path.Combine(txtDir.Text.Trim(), SetupEngine.ExeName);
                if (File.Exists(exePath)) {
                    ProcessStartInfo psi = new ProcessStartInfo(exePath);
                    psi.WorkingDirectory = Path.GetDirectoryName(exePath);
                    psi.UseShellExecute = true;
                    Process.Start(psi);
                }
            }
            this.Close();
            return;
        }

        string dir = txtDir.Text.Trim();
        if (string.IsNullOrEmpty(dir)) {
            MessageBox.Show(this, "请选择有效的安装目录。", "提示", MessageBoxButtons.OK, MessageBoxIcon.Warning);
            return;
        }

        installing = true;
        txtDir.Enabled = false;
        btnBrowse.Enabled = false;
        chkDesktop.Enabled = false;
        chkStartMenu.Enabled = false;
        btnInstall.Enabled = false;
        btnCancel.Enabled = false;

        bool mkDesktop = chkDesktop.Checked;
        bool mkStart = chkStartMenu.Checked;

        Thread worker = new Thread(() => {
            try {
                SetupEngine.PerformInstall(dir, mkDesktop, mkStart, (pct, msg) => {
                    this.BeginInvoke((Action)(() => {
                        progressBar.Value = Math.Min(100, Math.Max(0, pct));
                        lblStatus.Text = msg;
                    }));
                });
                this.BeginInvoke((Action)(() => {
                    installing = false;
                    completed = true;
                    btnInstall.Text = "完成";
                    btnInstall.Enabled = true;
                    lblStatus.ForeColor = Color.FromArgb(22, 163, 74);
                    lblStatus.Text = "BT-Native v" + SetupEngine.AppVersion + " 安装成功！点击「完成」继续。";
                }));
            } catch (Exception ex) {
                this.BeginInvoke((Action)(() => {
                    installing = false;
                    txtDir.Enabled = true;
                    btnBrowse.Enabled = true;
                    chkDesktop.Enabled = true;
                    chkStartMenu.Enabled = true;
                    btnInstall.Enabled = true;
                    btnCancel.Enabled = true;
                    lblStatus.ForeColor = Color.FromArgb(220, 38, 38);
                    lblStatus.Text = "安装失败: " + ex.Message;
                    MessageBox.Show(this, "安装过程中遇到错误:\n" + ex.Message, "安装失败", MessageBoxButtons.OK, MessageBoxIcon.Error);
                }));
            }
        });
        worker.IsBackground = true;
        worker.Start();
    }
}

static class Program {
    [DllImport("user32.dll")]
    private static extern bool SetProcessDPIAware();

    [STAThread]
    static int Main(string[] args) {
        try { SetProcessDPIAware(); } catch { }
        Application.EnableVisualStyles();
        Application.SetCompatibleTextRenderingDefault(false);

        string defaultDir = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
            @"Programs\BT-Native"
        );
        bool silent = false;
        bool shortcuts = true;
        string customDir = defaultDir;

        foreach (string a in args) {
            if (string.Equals(a, "/S", StringComparison.OrdinalIgnoreCase) ||
                string.Equals(a, "--silent", StringComparison.OrdinalIgnoreCase)) {
                silent = true;
            } else if (string.Equals(a, "--no-shortcuts", StringComparison.OrdinalIgnoreCase)) {
                shortcuts = false;
            } else if (a.StartsWith("--dir=", StringComparison.OrdinalIgnoreCase)) {
                customDir = a.Substring(6).Trim('"');
            }
        }

        if (silent) {
            try {
                SetupEngine.PerformInstall(customDir, shortcuts, shortcuts, (p, m) => { });
                return 0;
            } catch (Exception ex) {
                Console.Error.WriteLine("Silent install failed: " + ex.Message);
                return 1;
            }
        }

        Application.Run(new SetupForm(customDir));
        return 0;
    }
}
"@
Set-Content -Path $SetupCs -Value $SetupCode -Encoding UTF8

$setupArgs = @(
    "/nologo",
    "/target:winexe",
    "/platform:x64",
    "/optimize+",
    "/out:$SetupExe",
    "/resource:$PayloadZip,BTNative.Payload.zip",
    "/r:System.dll",
    "/r:System.Drawing.dll",
    "/r:System.Windows.Forms.dll",
    "/r:System.IO.Compression.dll",
    "/r:System.IO.Compression.FileSystem.dll"
)
if (Test-Path $IconPath) {
    $setupArgs += "/win32icon:$IconPath"
}
$setupArgs += $SetupCs
& $CscExe @setupArgs
if ($LASTEXITCODE -ne 0) {
    throw "Failed to compile Setup Wizard ($SetupExe)"
}

Remove-Item -Recurse -Force $StageDir -ErrorAction SilentlyContinue

Write-Host ""
Write-Host "=========================================================" -ForegroundColor Green
Write-Host " Official Packages Ready:" -ForegroundColor Green
Get-Item $SetupExe, $PortableZip | ForEach-Object {
    $mb = [Math]::Round($_.Length / 1MB, 2)
    Write-Host ("  - {0} ({1} MB)" -f $_.FullName, $mb) -ForegroundColor Green
}
Write-Host "=========================================================" -ForegroundColor Green
