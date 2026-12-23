# Build release of BT-Native and package:
# 1. dist\BT-Native-Setup-v<Version>-x64.exe  (Standalone Windows GUI & Silent Installer + Uninstaller)
# 2. dist\BT-Native-Portable-v<Version>-x64.zip (Green Portable Archive)
# 3. dist\SHA256SUMS.txt                        (SHA-256 checksums for release assets)

param(
    [string]$Toolchain = "+stable-x86_64-pc-windows-gnullvm",
    [string]$Version = "",
    [ValidateSet("patch", "minor", "major", "none")]
    [string]$Bump = "patch",
    [switch]$SkipCargoBuild
)

$ErrorActionPreference = "Stop"

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
Set-Location $RepoRoot

$CargoTomlPath = Join-Path $RepoRoot "Cargo.toml"
$CargoTomlRaw = [System.IO.File]::ReadAllText($CargoTomlPath, [System.Text.Encoding]::UTF8)
$WsVerPattern = '(?ms)(\[workspace\.package\][^\[]*?^version\s*=\s*")(\d+\.\d+\.\d+)(")'
$VerMatch = [regex]::Match($CargoTomlRaw, $WsVerPattern)
if (-not $VerMatch.Success) {
    throw "Could not locate [workspace.package].version in Cargo.toml"
}
$CurrentVersion = $VerMatch.Groups[2].Value

if (-not [string]::IsNullOrWhiteSpace($Version)) {
    if ($Version -notmatch '^\d+\.\d+\.\d+$') {
        throw "Invalid -Version '$Version'. Expected semantic version like '0.1.1'."
    }
    $TargetVersion = $Version
} elseif ($SkipCargoBuild -or $Bump -eq "none") {
    $TargetVersion = $CurrentVersion
} else {
    $parts = $CurrentVersion.Split('.')
    [int]$maj = $parts[0]
    [int]$min = $parts[1]
    [int]$pat = $parts[2]
    switch ($Bump) {
        "major" { $maj++; $min = 0; $pat = 0 }
        "minor" { $min++; $pat = 0 }
        default { $pat++ }
    }
    $TargetVersion = "$maj.$min.$pat"
}

if ($TargetVersion -ne $CurrentVersion) {
    $UpdatedToml = [regex]::Replace(
        $CargoTomlRaw,
        $WsVerPattern,
        ('${1}' + $TargetVersion + '${3}'),
        1
    )
    [System.IO.File]::WriteAllText($CargoTomlPath, $UpdatedToml, (New-Object System.Text.UTF8Encoding($false)))
    Write-Host "[0/4] Bumped workspace version: $CurrentVersion -> $TargetVersion (Cargo.toml)" -ForegroundColor Yellow
} else {
    Write-Host "[0/4] Using version: $TargetVersion" -ForegroundColor Yellow
}
$Version = $TargetVersion

$DistDir = Join-Path $RepoRoot "dist"
$StageDir = Join-Path $DistDir "_stage"
$IconPath = Join-Path $RepoRoot "assets\icon\app.ico"

New-Item -ItemType Directory -Force -Path $DistDir | Out-Null
if (Test-Path $StageDir) { Remove-Item -Recurse -Force $StageDir }
New-Item -ItemType Directory -Force -Path $StageDir | Out-Null

try {
    if (-not $SkipCargoBuild) {
        Write-Host "[1/4] Building LTO-optimized release binary (bt-app.exe)..." -ForegroundColor Cyan
        if ([string]::IsNullOrWhiteSpace($Toolchain)) {
            & cargo build --release -p bt-app
        } else {
            & cargo $Toolchain build --release -p bt-app
        }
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
- app.ico             应用与系统托盘图标
- uninstall.exe       卸载程序 (安装版自动生成)

默认本地加密数据库与配置目录:
%APPDATA%\bt-native\bt-client\data\

项目地址:
https://github.com/HebeDich/bt-native
"@
    Set-Content -Path (Join-Path $PayloadDir "README.txt") -Value $ReadmeText -Encoding UTF8

    # Built-in .NET Framework 4.x x64 C# 5 compiler (preinstalled on Windows 10/11)
    $CscExe = "C:\Windows\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
    if (-not (Test-Path $CscExe)) {
        throw "Could not find csc.exe at $CscExe"
    }

    $UninstallTemplate = @'
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Security.Principal;
using System.Threading;
using System.Windows.Forms;
using Microsoft.Win32;

[assembly: AssemblyTitle("BT-Native Uninstaller")]
[assembly: AssemblyDescription("BT-Native Uninstaller (x64)")]
[assembly: AssemblyCompany("BT-Native Project")]
[assembly: AssemblyProduct("BT-Native")]
[assembly: AssemblyVersion("__VERSION__.0")]
[assembly: AssemblyFileVersion("__VERSION__.0")]

static class UninstallEngine {
    public const string AppName = "BT-Native";
    public const string AppVersion = "__VERSION__";
    public const string ExeName = "BT-Native.exe";
    public const string UninstallSubKey = @"Software\Microsoft\Windows\CurrentVersion\Uninstall\BT-Native";
    public const string AppPathsSubKey = @"Software\Microsoft\Windows\CurrentVersion\App Paths\BT-Native.exe";
    public const string RunSubKey = @"Software\Microsoft\Windows\CurrentVersion\Run";
    public const string RunValueName = "BT-Native";

    private static readonly string[] KnownPayloadFiles = new[] {
        "BT-Native.exe",
        "WebView2Loader.dll",
        "app.ico",
        "README.txt"
    };

    public static string GetUserDataDir() {
        return Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData),
            @"bt-native\bt-client\data"
        );
    }

    public static bool IsSafeAppDir(string dir) {
        if (string.IsNullOrEmpty(dir)) return false;
        string norm;
        try {
            norm = Path.GetFullPath(dir).TrimEnd('\\');
        } catch {
            return false;
        }
        string root = Path.GetPathRoot(norm);
        if (string.IsNullOrEmpty(root)) return false;
        if (string.Equals(norm, root.TrimEnd('\\'), StringComparison.OrdinalIgnoreCase)) return false;

        string[] forbidden = new[] {
            Environment.GetFolderPath(Environment.SpecialFolder.Windows),
            Environment.GetFolderPath(Environment.SpecialFolder.System),
            Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles),
            Environment.GetFolderPath(Environment.SpecialFolder.ProgramFilesX86),
            Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory),
            Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),
            Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments)
        };
        foreach (string f in forbidden) {
            if (!string.IsNullOrEmpty(f)) {
                string fn = Path.GetFullPath(f).TrimEnd('\\');
                if (string.Equals(norm, fn, StringComparison.OrdinalIgnoreCase)) return false;
            }
        }
        return true;
    }

    public static bool IsAdministrator() {
        try {
            WindowsIdentity id = WindowsIdentity.GetCurrent();
            WindowsPrincipal p = new WindowsPrincipal(id);
            return p.IsInRole(WindowsBuiltInRole.Administrator);
        } catch {
            return false;
        }
    }

    public static void StopRunningProcesses(string appDir) {
        string normDir = string.Empty;
        try { normDir = Path.GetFullPath(appDir).TrimEnd('\\') + "\\"; } catch { }

        List<Process> targets = new List<Process>();
        foreach (string name in new[] { "BT-Native", "bt-app" }) {
            Process[] list = Process.GetProcessesByName(name);
            foreach (Process p in list) {
                bool match = true;
                try {
                    string exePath = p.MainModule.FileName;
                    if (!string.IsNullOrEmpty(normDir) && !string.IsNullOrEmpty(exePath)) {
                        match = exePath.StartsWith(normDir, StringComparison.OrdinalIgnoreCase);
                    }
                } catch {
                    match = true;
                }
                if (match) targets.Add(p);
                else p.Dispose();
            }
        }

        foreach (Process p in targets) {
            try {
                if (!p.HasExited) p.CloseMainWindow();
            } catch { }
        }
        DateTime deadline = DateTime.UtcNow.AddMilliseconds(2500);
        foreach (Process p in targets) {
            try {
                int remain = (int)(deadline - DateTime.UtcNow).TotalMilliseconds;
                if (!p.HasExited && remain > 0) p.WaitForExit(remain);
            } catch { }
        }
        foreach (Process p in targets) {
            try {
                if (!p.HasExited) {
                    p.Kill();
                    p.WaitForExit(3000);
                }
            } catch { }
            p.Dispose();
        }
    }

    private static string ResolveShortcutTarget(string lnkPath) {
        try {
            Type shellType = Type.GetTypeFromProgID("WScript.Shell");
            if (shellType == null) return null;
            object shell = Activator.CreateInstance(shellType);
            object sc = shellType.InvokeMember("CreateShortcut", BindingFlags.InvokeMethod, null, shell, new object[] { lnkPath });
            object target = sc.GetType().InvokeMember("TargetPath", BindingFlags.GetProperty, null, sc, null);
            return target as string;
        } catch {
            return null;
        }
    }

    private static bool DeleteFileWithRetry(string path) {
        for (int i = 0; i < 8; i++) {
            if (!File.Exists(path)) return true;
            try {
                File.SetAttributes(path, FileAttributes.Normal);
                File.Delete(path);
                return true;
            } catch {
                Thread.Sleep(300);
            }
        }
        return !File.Exists(path);
    }

    private static void DeleteDirectorySafe(string dir) {
        for (int i = 0; i < 5; i++) {
            if (!Directory.Exists(dir)) return;
            try {
                Directory.Delete(dir, true);
                return;
            } catch {
                Thread.Sleep(350);
            }
        }
    }

    public static void PerformUninstall(string appDir, bool purgeData) {
        if (!IsSafeAppDir(appDir)) {
            throw new InvalidOperationException("卸载路径不安全，已取消操作: " + appDir);
        }
        string normDir = Path.GetFullPath(appDir).TrimEnd('\\');
        string expectedExe = Path.Combine(normDir, ExeName);

        StopRunningProcesses(normDir);

        // Remove known payload files (preserves any unrelated user files)
        foreach (string fname in KnownPayloadFiles) {
            DeleteFileWithRetry(Path.Combine(normDir, fname));
        }

        if (purgeData) {
            string wvCache = Path.Combine(normDir, "BT-Native.exe.WebView2");
            if (Directory.Exists(wvCache)) DeleteDirectorySafe(wvCache);
            string userData = GetUserDataDir();
            if (Directory.Exists(userData)) DeleteDirectorySafe(userData);
        }

        // Remove Desktop shortcut only if it belongs to this install (or is broken)
        string desktopLnk = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory),
            "BT-Native.lnk"
        );
        if (File.Exists(desktopLnk)) {
            string target = ResolveShortcutTarget(desktopLnk);
            if (string.IsNullOrEmpty(target) ||
                string.Equals(Path.GetFullPath(target), expectedExe, StringComparison.OrdinalIgnoreCase) ||
                !File.Exists(target)) {
                try { File.Delete(desktopLnk); } catch { }
            }
        }

        // Remove Start Menu program folder
        string startMenuDir = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.Programs),
            "BT-Native"
        );
        if (Directory.Exists(startMenuDir)) {
            string smLnk = Path.Combine(startMenuDir, "BT-Native.lnk");
            string target = File.Exists(smLnk) ? ResolveShortcutTarget(smLnk) : null;
            if (string.IsNullOrEmpty(target) ||
                string.Equals(Path.GetFullPath(target), expectedExe, StringComparison.OrdinalIgnoreCase) ||
                !File.Exists(target)) {
                try { Directory.Delete(startMenuDir, true); } catch { }
            }
        }

        // Clean registry entries (Uninstall, App Paths, Run autostart)
        try { Registry.CurrentUser.DeleteSubKeyTree(UninstallSubKey, false); } catch { }
        try { Registry.CurrentUser.DeleteSubKeyTree(AppPathsSubKey, false); } catch { }
        try {
            using (RegistryKey runKey = Registry.CurrentUser.OpenSubKey(RunSubKey, true)) {
                if (runKey != null) runKey.DeleteValue(RunValueName, false);
            }
        } catch { }
        if (IsAdministrator()) {
            try { Registry.LocalMachine.DeleteSubKeyTree(UninstallSubKey, false); } catch { }
            try { Registry.LocalMachine.DeleteSubKeyTree(AppPathsSubKey, false); } catch { }
        }

        // Schedule delayed removal of uninstall.exe and plain rmdir (removes folder ONLY if empty)
        string selfExe = Assembly.GetExecutingAssembly().Location;
        string cmdArgs = string.Format(
            "/C ping 127.0.0.1 -n 3 > nul & del /F /Q \"{0}\" > nul 2>&1 & rmdir \"{1}\" > nul 2>&1",
            selfExe,
            normDir
        );
        ProcessStartInfo psi = new ProcessStartInfo("cmd.exe", cmdArgs);
        psi.WorkingDirectory = Path.GetTempPath();
        psi.CreateNoWindow = true;
        psi.UseShellExecute = false;
        Process.Start(psi);
    }
}

sealed class UninstallForm : Form {
    private readonly CheckBox chkPurgeData;

    public bool PurgeData {
        get { return chkPurgeData.Checked; }
    }

    public UninstallForm(string appDir) {
        this.Text = "BT-Native v" + UninstallEngine.AppVersion + " 卸载向导";
        this.AutoScaleMode = AutoScaleMode.Dpi;
        this.AutoScaleDimensions = new SizeF(96f, 96f);
        this.StartPosition = FormStartPosition.CenterScreen;
        this.FormBorderStyle = FormBorderStyle.FixedDialog;
        this.MaximizeBox = false;
        this.MinimizeBox = false;
        this.ClientSize = new Size(490, 252);
        this.BackColor = Color.FromArgb(248, 250, 252);
        this.Font = new Font("Microsoft YaHei UI", 9.0f, FontStyle.Regular);
        try { this.Icon = Icon.ExtractAssociatedIcon(Assembly.GetExecutingAssembly().Location); } catch { }

        Panel header = new Panel();
        header.Dock = DockStyle.Top;
        header.Height = 68;
        header.BackColor = Color.FromArgb(17, 21, 28);

        PictureBox pic = new PictureBox();
        pic.Bounds = new Rectangle(20, 14, 40, 40);
        pic.SizeMode = PictureBoxSizeMode.StretchImage;
        if (this.Icon != null) pic.Image = this.Icon.ToBitmap();
        header.Controls.Add(pic);

        Label lblTitle = new Label();
        lblTitle.Text = "卸载 BT-Native v" + UninstallEngine.AppVersion;
        lblTitle.Font = new Font("Microsoft YaHei UI", 12.0f, FontStyle.Bold);
        lblTitle.ForeColor = Color.FromArgb(241, 245, 249);
        lblTitle.AutoSize = true;
        lblTitle.Location = new Point(72, 13);
        header.Controls.Add(lblTitle);

        Label lblSub = new Label();
        lblSub.Text = "确认从当前计算机移除 BT-Native";
        lblSub.ForeColor = Color.FromArgb(148, 163, 184);
        lblSub.AutoSize = true;
        lblSub.Location = new Point(74, 39);
        header.Controls.Add(lblSub);
        this.Controls.Add(header);

        Label lblPath = new Label();
        lblPath.Text = "安装目录: " + appDir;
        lblPath.ForeColor = Color.FromArgb(30, 41, 59);
        lblPath.AutoSize = false;
        lblPath.AutoEllipsis = true;
        lblPath.Bounds = new Rectangle(22, 86, 446, 22);
        this.Controls.Add(lblPath);

        Label lblKeep = new Label();
        lblKeep.Text = "默认会保留您的主机/面板加密数据库，仅删除程序本体、快捷方式与启动项。";
        lblKeep.ForeColor = Color.FromArgb(71, 85, 105);
        lblKeep.AutoSize = false;
        lblKeep.Bounds = new Rectangle(22, 112, 446, 36);
        this.Controls.Add(lblKeep);

        chkPurgeData = new CheckBox();
        chkPurgeData.Text = "同时删除本地加密数据与 WebView2 缓存（不可恢复）";
        chkPurgeData.Checked = false;
        chkPurgeData.AutoSize = true;
        chkPurgeData.Location = new Point(22, 152);
        this.Controls.Add(chkPurgeData);

        Label lblDataPath = new Label();
        lblDataPath.Text = "数据目录: " + UninstallEngine.GetUserDataDir();
        lblDataPath.ForeColor = Color.FromArgb(100, 116, 139);
        lblDataPath.AutoSize = false;
        lblDataPath.AutoEllipsis = true;
        lblDataPath.Bounds = new Rectangle(40, 175, 428, 18);
        this.Controls.Add(lblDataPath);

        Button btnUninstall = new Button();
        btnUninstall.Text = "卸载";
        btnUninstall.Bounds = new Rectangle(276, 206, 94, 32);
        btnUninstall.BackColor = Color.FromArgb(220, 38, 38);
        btnUninstall.ForeColor = Color.White;
        btnUninstall.FlatStyle = FlatStyle.Flat;
        btnUninstall.FlatAppearance.BorderSize = 0;
        btnUninstall.DialogResult = DialogResult.Yes;
        this.Controls.Add(btnUninstall);

        Button btnCancel = new Button();
        btnCancel.Text = "取消";
        btnCancel.Bounds = new Rectangle(378, 206, 90, 32);
        btnCancel.FlatStyle = FlatStyle.System;
        btnCancel.DialogResult = DialogResult.Cancel;
        this.Controls.Add(btnCancel);

        this.AcceptButton = btnCancel;
        this.CancelButton = btnCancel;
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

        bool silent = false;
        bool purgeData = false;
        foreach (string a in args) {
            if (string.Equals(a, "/S", StringComparison.OrdinalIgnoreCase) ||
                string.Equals(a, "--silent", StringComparison.OrdinalIgnoreCase)) {
                silent = true;
            } else if (string.Equals(a, "--purge-data", StringComparison.OrdinalIgnoreCase)) {
                purgeData = true;
            } else if (string.Equals(a, "--help", StringComparison.OrdinalIgnoreCase) ||
                       string.Equals(a, "/?", StringComparison.OrdinalIgnoreCase)) {
                MessageBox.Show(
                    "用法:\n  uninstall.exe [/S|--silent] [--purge-data]",
                    "BT-Native 卸载参数",
                    MessageBoxButtons.OK,
                    MessageBoxIcon.Information
                );
                return 0;
            }
        }

        bool createdNew;
        using (Mutex mutex = new Mutex(true, @"Local\BT-Native-Uninstall-Mutex", out createdNew)) {
            if (!createdNew) {
                if (!silent) {
                    MessageBox.Show("BT-Native 卸载向导已经在运行中。", "提示", MessageBoxButtons.OK, MessageBoxIcon.Information);
                }
                return 0;
            }

            string appDir = Path.GetDirectoryName(Assembly.GetExecutingAssembly().Location);
            if (!silent) {
                using (UninstallForm form = new UninstallForm(appDir)) {
                    if (form.ShowDialog() != DialogResult.Yes) return 0;
                    purgeData = form.PurgeData;
                }
            }

            try {
                UninstallEngine.PerformUninstall(appDir, purgeData);
                if (!silent) {
                    MessageBox.Show(
                        purgeData
                            ? "BT-Native 及本地数据已卸载完成。"
                            : "BT-Native 已成功卸载（您的本地加密数据已保留）。",
                        "卸载完成",
                        MessageBoxButtons.OK,
                        MessageBoxIcon.Information
                    );
                }
                return 0;
            } catch (Exception ex) {
                if (!silent) {
                    MessageBox.Show("卸载过程中出现错误:\n" + ex.Message, "BT-Native 卸载失败", MessageBoxButtons.OK, MessageBoxIcon.Error);
                } else {
                    Console.Error.WriteLine("Uninstall failed: " + ex.Message);
                }
                return 1;
            }
        }
    }
}
'@

    $UninstallCode = $UninstallTemplate.Replace("__VERSION__", $Version)
    $UninstallCs = Join-Path $StageDir "Uninstall.cs"
    $UninstallExe = Join-Path $PayloadDir "uninstall.exe"
    Set-Content -Path $UninstallCs -Value $UninstallCode -Encoding UTF8

    $uninstArgs = @(
        "/nologo",
        "/target:winexe",
        "/platform:x64",
        "/optimize+",
        "/out:$UninstallExe",
        "/r:System.dll",
        "/r:System.Drawing.dll",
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
    $SetupTemplate = @'
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.IO.Compression;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Security.Principal;
using System.Text;
using System.Threading;
using System.Windows.Forms;
using Microsoft.Win32;

[assembly: AssemblyTitle("BT-Native Setup")]
[assembly: AssemblyDescription("BT-Native Official Installer (x64)")]
[assembly: AssemblyCompany("BT-Native Project")]
[assembly: AssemblyProduct("BT-Native")]
[assembly: AssemblyVersion("__VERSION__.0")]
[assembly: AssemblyFileVersion("__VERSION__.0")]

sealed class ExistingInstallInfo {
    public bool Found;
    public string InstallDir;
    public string Version;
    public string InstallDate;
    public string Source;
    public bool FoundInMachineHive;
    public bool HasDesktopShortcut;
    public bool HasStartMenuShortcut;
    public bool HasAutoStart;
}

sealed class InstallOptions {
    public string TargetDir;
    public bool CreateDesktopShortcut;
    public bool CreateStartMenuShortcut;
    public bool EnableAutoStart;
    public bool LaunchAfterInstall;
    public bool UpdateMachineHive;
    public bool IsSilent;
    public bool ElevatedAttempted;
    public string PreviousInstallDir;
}

static class SetupEngine {
    public const string AppName = "BT-Native";
    public const string AppVersion = "__VERSION__";
    public const string ExeName = "BT-Native.exe";
    public const string ProjectUrl = "https://github.com/HebeDich/bt-native";
    public const string UninstallSubKey = @"Software\Microsoft\Windows\CurrentVersion\Uninstall\BT-Native";
    public const string AppPathsSubKey = @"Software\Microsoft\Windows\CurrentVersion\App Paths\BT-Native.exe";
    public const string RunSubKey = @"Software\Microsoft\Windows\CurrentVersion\Run";
    public const string RunValueName = "BT-Native";
    public const string PayloadResourceName = "BTNative.Payload.zip";
    public const long FreeSpaceBufferBytes = 50L * 1024L * 1024L;

    public static string GetDefaultInstallDir() {
        return Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
            @"Programs\BT-Native"
        );
    }

    public static string GetDesktopShortcutPath() {
        return Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory),
            "BT-Native.lnk"
        );
    }

    public static string GetStartMenuDir() {
        return Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.Programs),
            "BT-Native"
        );
    }

    public static bool IsAdministrator() {
        try {
            WindowsIdentity id = WindowsIdentity.GetCurrent();
            WindowsPrincipal p = new WindowsPrincipal(id);
            return p.IsInRole(WindowsBuiltInRole.Administrator);
        } catch {
            return false;
        }
    }

    public static string ExtractDirFromCommand(string raw) {
        if (string.IsNullOrEmpty(raw)) return null;
        string s = raw.Trim();
        if (s.Length == 0) return null;

        string pathPart;
        if (s.StartsWith("\"")) {
            int endQuote = s.IndexOf('"', 1);
            pathPart = endQuote > 1 ? s.Substring(1, endQuote - 1) : s.Trim('"');
        } else {
            int commaIdx = s.LastIndexOf(',');
            if (commaIdx > 2 && commaIdx < s.Length - 1) {
                string tail = s.Substring(commaIdx + 1).Trim();
                int iconIdx;
                if (int.TryParse(tail, out iconIdx)) {
                    s = s.Substring(0, commaIdx);
                }
            }
            int exeIdx = s.IndexOf(".exe", StringComparison.OrdinalIgnoreCase);
            pathPart = exeIdx >= 0 ? s.Substring(0, exeIdx + 4) : s;
        }
        pathPart = pathPart.Trim().Trim('"');
        if (pathPart.Length == 0) return null;

        try {
            if (pathPart.EndsWith(".exe", StringComparison.OrdinalIgnoreCase)) {
                return Path.GetDirectoryName(Path.GetFullPath(pathPart));
            }
            return Path.GetFullPath(pathPart).TrimEnd('\\');
        } catch {
            return null;
        }
    }

    private static string ReadUninstallDir(RegistryKey key) {
        string loc = key.GetValue("InstallLocation") as string;
        if (!string.IsNullOrEmpty(loc)) {
            string cleaned = ExtractDirFromCommand(loc);
            if (!string.IsNullOrEmpty(cleaned)) return cleaned;
        }
        string icon = key.GetValue("DisplayIcon") as string;
        if (!string.IsNullOrEmpty(icon)) {
            string fromIcon = ExtractDirFromCommand(icon);
            if (!string.IsNullOrEmpty(fromIcon)) return fromIcon;
        }
        string uninst = key.GetValue("UninstallString") as string;
        if (!string.IsNullOrEmpty(uninst)) {
            string fromUninst = ExtractDirFromCommand(uninst);
            if (!string.IsNullOrEmpty(fromUninst)) return fromUninst;
        }
        return null;
    }

    private static bool TryReadUninstallKey(RegistryHive hive, RegistryView view, string sourceLabel, ExistingInstallInfo info) {
        try {
            using (RegistryKey baseKey = RegistryKey.OpenBaseKey(hive, view))
            using (RegistryKey key = baseKey.OpenSubKey(UninstallSubKey, false)) {
                if (key == null) return false;
                string dir = ReadUninstallDir(key);
                string err;
                string norm;
                if (!ValidateTargetDir(dir, out norm, out err)) return false;

                info.Found = true;
                info.InstallDir = norm;
                info.Version = (key.GetValue("DisplayVersion") as string) ?? "";
                info.InstallDate = (key.GetValue("InstallDate") as string) ?? "";
                info.Source = sourceLabel;
                info.FoundInMachineHive = (hive == RegistryHive.LocalMachine);
                return true;
            }
        } catch {
            return false;
        }
    }

    private static bool TryReadAppPathsKey(RegistryHive hive, RegistryView view, string sourceLabel, ExistingInstallInfo info) {
        try {
            using (RegistryKey baseKey = RegistryKey.OpenBaseKey(hive, view))
            using (RegistryKey key = baseKey.OpenSubKey(AppPathsSubKey, false)) {
                if (key == null) return false;
                string raw = (key.GetValue("Path") as string) ?? (key.GetValue("") as string);
                string dir = ExtractDirFromCommand(raw);
                string err;
                string norm;
                if (!ValidateTargetDir(dir, out norm, out err)) return false;

                info.Found = true;
                info.InstallDir = norm;
                info.Source = sourceLabel;
                info.FoundInMachineHive = (hive == RegistryHive.LocalMachine);
                string exe = Path.Combine(norm, ExeName);
                if (File.Exists(exe)) {
                    try {
                        FileVersionInfo fvi = FileVersionInfo.GetVersionInfo(exe);
                        if (!string.IsNullOrEmpty(fvi.ProductVersion)) info.Version = fvi.ProductVersion;
                    } catch { }
                }
                return true;
            }
        } catch {
            return false;
        }
    }

    public static ExistingInstallInfo DetectExistingInstall() {
        ExistingInstallInfo info = new ExistingInstallInfo();
        info.Version = "";
        info.InstallDate = "";
        info.Source = "";

        if (!TryReadUninstallKey(RegistryHive.CurrentUser, RegistryView.Default, "HKCU Uninstall", info) &&
            !TryReadUninstallKey(RegistryHive.LocalMachine, RegistryView.Registry64, "HKLM64 Uninstall", info) &&
            !TryReadUninstallKey(RegistryHive.LocalMachine, RegistryView.Registry32, "HKLM32 Uninstall", info) &&
            !TryReadAppPathsKey(RegistryHive.CurrentUser, RegistryView.Default, "HKCU App Paths", info) &&
            !TryReadAppPathsKey(RegistryHive.LocalMachine, RegistryView.Registry64, "HKLM64 App Paths", info) &&
            !TryReadAppPathsKey(RegistryHive.LocalMachine, RegistryView.Registry32, "HKLM32 App Paths", info)) {
            // Fallback: inspect running process executable path
            foreach (string name in new[] { "BT-Native", "bt-app" }) {
                try {
                    foreach (Process p in Process.GetProcessesByName(name)) {
                        try {
                            string exe = p.MainModule.FileName;
                            string dir = Path.GetDirectoryName(exe);
                            string norm;
                            string err;
                            if (ValidateTargetDir(dir, out norm, out err) && File.Exists(exe)) {
                                info.Found = true;
                                info.InstallDir = norm;
                                info.Source = "Running Process";
                                try {
                                    FileVersionInfo fvi = FileVersionInfo.GetVersionInfo(exe);
                                    if (!string.IsNullOrEmpty(fvi.ProductVersion)) info.Version = fvi.ProductVersion;
                                } catch { }
                                break;
                            }
                        } catch { }
                        p.Dispose();
                    }
                } catch { }
                if (info.Found) break;
            }
        }

        if (info.Found && string.IsNullOrEmpty(info.Version)) {
            string exe = Path.Combine(info.InstallDir, ExeName);
            if (File.Exists(exe)) {
                try {
                    FileVersionInfo fvi = FileVersionInfo.GetVersionInfo(exe);
                    if (!string.IsNullOrEmpty(fvi.ProductVersion)) info.Version = fvi.ProductVersion;
                } catch { }
            }
        }

        info.HasDesktopShortcut = File.Exists(GetDesktopShortcutPath());
        info.HasStartMenuShortcut = File.Exists(Path.Combine(GetStartMenuDir(), "BT-Native.lnk"));
        try {
            using (RegistryKey runKey = Registry.CurrentUser.OpenSubKey(RunSubKey, false)) {
                if (runKey != null) {
                    string val = runKey.GetValue(RunValueName) as string;
                    info.HasAutoStart = !string.IsNullOrEmpty(val);
                }
            }
        } catch { }

        return info;
    }

    public static string DetectWebView2Version() {
        string subKey = @"Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
        string[] paths = new[] {
            @"SOFTWARE\WOW6432Node\" + subKey,
            @"SOFTWARE\" + subKey
        };
        foreach (string p in paths) {
            try {
                using (RegistryKey k = Registry.LocalMachine.OpenSubKey(p, false)) {
                    string pv = k != null ? k.GetValue("pv") as string : null;
                    if (!string.IsNullOrEmpty(pv) && pv != "0.0.0.0") return pv;
                }
            } catch { }
        }
        try {
            using (RegistryKey k = Registry.CurrentUser.OpenSubKey(@"Software\" + subKey, false)) {
                string pv = k != null ? k.GetValue("pv") as string : null;
                if (!string.IsNullOrEmpty(pv) && pv != "0.0.0.0") return pv;
            }
        } catch { }
        return null;
    }

    public static int CompareVersions(string a, string b) {
        Version va = ParseLooseVersion(a);
        Version vb = ParseLooseVersion(b);
        return va.CompareTo(vb);
    }

    private static Version ParseLooseVersion(string raw) {
        if (string.IsNullOrEmpty(raw)) return new Version(0, 0, 0, 0);
        string clean = raw.Trim().TrimStart('v', 'V');
        int dash = clean.IndexOf('-');
        if (dash >= 0) clean = clean.Substring(0, dash);
        string[] parts = clean.Split('.');
        int[] nums = new int[4];
        for (int i = 0; i < Math.Min(4, parts.Length); i++) {
            int n;
            if (int.TryParse(parts[i], out n) && n >= 0) nums[i] = n;
        }
        return new Version(nums[0], nums[1], nums[2], nums[3]);
    }

    public static string FormatInstallDate(string yyyymmdd) {
        if (!string.IsNullOrEmpty(yyyymmdd) && yyyymmdd.Length == 8) {
            return yyyymmdd.Substring(0, 4) + "-" + yyyymmdd.Substring(4, 2) + "-" + yyyymmdd.Substring(6, 2);
        }
        return "";
    }

    public static string FormatBytes(long bytes) {
        if (bytes >= 1024L * 1024L * 1024L) {
            return string.Format("{0:0.0} GB", bytes / (1024.0 * 1024.0 * 1024.0));
        }
        if (bytes >= 1024L * 1024L) {
            return string.Format("{0:0.0} MB", bytes / (1024.0 * 1024.0));
        }
        if (bytes >= 1024L) {
            return string.Format("{0:0.0} KB", bytes / 1024.0);
        }
        return bytes + " B";
    }

    public static bool ValidateTargetDir(string rawDir, out string normalized, out string error) {
        normalized = "";
        error = "";
        if (string.IsNullOrEmpty(rawDir) || rawDir.Trim().Length == 0) {
            error = "请选择有效的安装目录。";
            return false;
        }
        string trimmed = rawDir.Trim().Trim('"');
        try {
            if (!Path.IsPathRooted(trimmed)) {
                error = "安装目录必须是包含盘符的绝对路径。";
                return false;
            }
            normalized = Path.GetFullPath(trimmed).TrimEnd('\\');
        } catch (Exception ex) {
            error = "安装目录格式无效: " + ex.Message;
            return false;
        }

        string root = Path.GetPathRoot(normalized);
        if (string.IsNullOrEmpty(root) ||
            string.Equals(normalized, root.TrimEnd('\\'), StringComparison.OrdinalIgnoreCase)) {
            error = "不能直接安装到磁盘根目录，请指定子文件夹（例如 ...\\BT-Native）。";
            return false;
        }

        string[] forbidden = new[] {
            Environment.GetFolderPath(Environment.SpecialFolder.Windows),
            Environment.GetFolderPath(Environment.SpecialFolder.System),
            Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles),
            Environment.GetFolderPath(Environment.SpecialFolder.ProgramFilesX86),
            Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory),
            Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),
            Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments)
        };
        foreach (string f in forbidden) {
            if (!string.IsNullOrEmpty(f)) {
                string fn = Path.GetFullPath(f).TrimEnd('\\');
                if (string.Equals(normalized, fn, StringComparison.OrdinalIgnoreCase)) {
                    error = "不能直接安装到系统或用户根目录，请指定独立子文件夹（例如 " + Path.Combine(fn, "BT-Native") + "）。";
                    return false;
                }
            }
        }
        return true;
    }

    public static long GetPayloadUncompressedBytes() {
        Assembly asm = Assembly.GetExecutingAssembly();
        using (Stream resStream = asm.GetManifestResourceStream(PayloadResourceName)) {
            if (resStream == null) return 0;
            using (ZipArchive archive = new ZipArchive(resStream, ZipArchiveMode.Read)) {
                long total = 0;
                foreach (ZipArchiveEntry entry in archive.Entries) {
                    total += entry.Length;
                }
                return total;
            }
        }
    }

    public static long GetAvailableDiskBytes(string dir) {
        try {
            string root = Path.GetPathRoot(Path.GetFullPath(dir));
            if (string.IsNullOrEmpty(root)) return -1;
            DriveInfo di = new DriveInfo(root);
            if (!di.IsReady) return -1;
            return di.AvailableFreeSpace;
        } catch {
            return -1;
        }
    }

    public static bool CanWriteToDirectory(string targetDir) {
        try {
            string probeDir = Path.GetFullPath(targetDir);
            while (!Directory.Exists(probeDir)) {
                string parent = Path.GetDirectoryName(probeDir);
                if (string.IsNullOrEmpty(parent) || string.Equals(parent, probeDir, StringComparison.OrdinalIgnoreCase)) {
                    return false;
                }
                probeDir = parent;
            }
            string probeFile = Path.Combine(probeDir, ".bt_native_write_probe_" + Guid.NewGuid().ToString("N"));
            using (FileStream fs = new FileStream(probeFile, FileMode.CreateNew, FileAccess.Write, FileShare.None, 1, FileOptions.DeleteOnClose)) {
                fs.WriteByte(1);
            }
            return true;
        } catch {
            return false;
        }
    }

    public static bool RelaunchElevated(InstallOptions opts) {
        List<string> argList = new List<string>();
        argList.Add("--elevated");
        argList.Add("--dir=\"" + opts.TargetDir + "\"");
        if (opts.IsSilent) argList.Add("--silent");
        if (!opts.CreateDesktopShortcut) argList.Add("--no-desktop");
        if (!opts.CreateStartMenuShortcut) argList.Add("--no-startmenu");
        argList.Add(opts.EnableAutoStart ? "--autostart" : "--no-autostart");
        argList.Add(opts.LaunchAfterInstall ? "--launch" : "--no-launch");

        ProcessStartInfo psi = new ProcessStartInfo(Assembly.GetExecutingAssembly().Location, string.Join(" ", argList.ToArray()));
        psi.Verb = "runas";
        psi.UseShellExecute = true;
        try {
            Process.Start(psi);
            return true;
        } catch {
            return false;
        }
    }

    public static List<Process> FindRunningAppProcesses() {
        List<Process> result = new List<Process>();
        foreach (string procName in new[] { "BT-Native", "bt-app" }) {
            foreach (Process p in Process.GetProcessesByName(procName)) {
                try {
                    if (!p.HasExited) result.Add(p);
                    else p.Dispose();
                } catch {
                    p.Dispose();
                }
            }
        }
        return result;
    }

    public static void StopProcessesGracefully(List<Process> procs) {
        foreach (Process p in procs) {
            try {
                if (!p.HasExited) p.CloseMainWindow();
            } catch { }
        }
        DateTime deadline = DateTime.UtcNow.AddMilliseconds(2500);
        foreach (Process p in procs) {
            try {
                int remain = (int)(deadline - DateTime.UtcNow).TotalMilliseconds;
                if (!p.HasExited && remain > 0) p.WaitForExit(remain);
            } catch { }
        }
        foreach (Process p in procs) {
            try {
                if (!p.HasExited) {
                    p.Kill();
                    p.WaitForExit(4000);
                }
            } catch { }
            p.Dispose();
        }
    }

    private static void ExtractEntryWithRetry(ZipArchiveEntry entry, string destPath) {
        for (int attempt = 0; attempt < 8; attempt++) {
            try {
                if (File.Exists(destPath)) {
                    try { File.SetAttributes(destPath, FileAttributes.Normal); } catch { }
                }
                using (Stream inS = entry.Open())
                using (FileStream outS = new FileStream(destPath, FileMode.Create, FileAccess.Write, FileShare.None)) {
                    inS.CopyTo(outS);
                }
                return;
            } catch (IOException) {
                if (attempt == 7) throw;
                Thread.Sleep(350);
            } catch (UnauthorizedAccessException) {
                if (attempt == 7) throw;
                Thread.Sleep(350);
            }
        }
    }

    public static void PerformInstall(InstallOptions opts, Action<int, string> onProgress) {
        string normDir;
        string valErr;
        if (!ValidateTargetDir(opts.TargetDir, out normDir, out valErr)) {
            throw new InvalidOperationException(valErr);
        }
        opts.TargetDir = normDir;

        long requiredBytes = GetPayloadUncompressedBytes();
        long freeBytes = GetAvailableDiskBytes(normDir);
        if (freeBytes >= 0 && requiredBytes > 0 && freeBytes < requiredBytes + FreeSpaceBufferBytes) {
            throw new IOException(string.Format(
                "目标磁盘可用空间不足（需要至少 {0}，当前可用 {1}）。",
                FormatBytes(requiredBytes + FreeSpaceBufferBytes),
                FormatBytes(freeBytes)
            ));
        }

        onProgress(8, "正在检查运行中的旧版本进程...");
        List<Process> running = FindRunningAppProcesses();
        if (running.Count > 0) {
            StopProcessesGracefully(running);
        }

        onProgress(18, "正在准备安装目录: " + normDir);
        Directory.CreateDirectory(normDir);

        string canonicalRoot = Path.GetFullPath(normDir).TrimEnd('\\') + "\\";

        onProgress(28, "正在释放主程序与运行库组件...");
        Assembly asm = Assembly.GetExecutingAssembly();
        using (Stream resStream = asm.GetManifestResourceStream(PayloadResourceName)) {
            if (resStream == null) {
                throw new InvalidOperationException("安装包内嵌载荷缺失 (" + PayloadResourceName + ")。");
            }
            using (ZipArchive archive = new ZipArchive(resStream, ZipArchiveMode.Read)) {
                int total = Math.Max(1, archive.Entries.Count);
                int idx = 0;
                foreach (ZipArchiveEntry entry in archive.Entries) {
                    idx++;
                    string relName = entry.FullName.Replace('/', '\\');
                    string destPath = Path.GetFullPath(Path.Combine(normDir, relName));
                    if (!destPath.StartsWith(canonicalRoot, StringComparison.OrdinalIgnoreCase)) {
                        throw new InvalidOperationException("检测到非法安装包条目路径: " + entry.FullName);
                    }
                    string parent = Path.GetDirectoryName(destPath);
                    if (!string.IsNullOrEmpty(parent)) {
                        Directory.CreateDirectory(parent);
                    }
                    if (!string.IsNullOrEmpty(entry.Name)) {
                        ExtractEntryWithRetry(entry, destPath);
                    }
                    int pct = 28 + (int)((idx * 50.0) / total);
                    onProgress(pct, "已写入: " + entry.FullName);
                }
            }
        }

        string installedExe = Path.Combine(normDir, ExeName);
        string uninstallExe = Path.Combine(normDir, "uninstall.exe");
        string desktopLnk = GetDesktopShortcutPath();
        string smDir = GetStartMenuDir();

        if (opts.CreateDesktopShortcut) {
            onProgress(82, "正在创建桌面快捷方式...");
            CreateShortcut(desktopLnk, installedExe, normDir, "BT-Native 多机 SSH 终端与宝塔面板工作台");
        } else if (File.Exists(desktopLnk)) {
            try { File.Delete(desktopLnk); } catch { }
        }

        if (opts.CreateStartMenuShortcut) {
            onProgress(87, "正在创建开始菜单快捷方式...");
            Directory.CreateDirectory(smDir);
            CreateShortcut(
                Path.Combine(smDir, "BT-Native.lnk"),
                installedExe,
                normDir,
                "BT-Native 多机 SSH 终端与宝塔面板工作台"
            );
            CreateShortcut(
                Path.Combine(smDir, "卸载 BT-Native.lnk"),
                uninstallExe,
                normDir,
                "卸载 BT-Native"
            );
        } else if (Directory.Exists(smDir)) {
            try { Directory.Delete(smDir, true); } catch { }
        }

        onProgress(92, "正在更新系统安装记录与启动项...");
        long totalBytes = 0;
        foreach (string f in Directory.GetFiles(normDir, "*", SearchOption.AllDirectories)) {
            try {
                // Skip WebView2 cache folder when estimating install size
                if (f.IndexOf("BT-Native.exe.WebView2\\", StringComparison.OrdinalIgnoreCase) >= 0) continue;
                totalBytes += new FileInfo(f).Length;
            } catch { }
        }
        WriteUninstallRegistry(Registry.CurrentUser, normDir, installedExe, uninstallExe, totalBytes);
        WriteAppPathsRegistry(Registry.CurrentUser, normDir, installedExe);
        if (opts.UpdateMachineHive && IsAdministrator()) {
            try {
                WriteUninstallRegistry(Registry.LocalMachine, normDir, installedExe, uninstallExe, totalBytes);
                WriteAppPathsRegistry(Registry.LocalMachine, normDir, installedExe);
            } catch { }
        }

        using (RegistryKey runKey = Registry.CurrentUser.CreateSubKey(RunSubKey)) {
            if (runKey != null) {
                if (opts.EnableAutoStart) {
                    runKey.SetValue(RunValueName, "\"" + installedExe + "\"");
                } else {
                    runKey.DeleteValue(RunValueName, false);
                }
            }
        }

        onProgress(100, "已完成！");
    }

    private static void WriteUninstallRegistry(RegistryKey root, string targetDir, string installedExe, string uninstallExe, long totalBytes) {
        Version ver = ParseLooseVersion(AppVersion);
        using (RegistryKey key = root.CreateSubKey(UninstallSubKey)) {
            if (key == null) return;
            key.SetValue("DisplayName", "BT-Native");
            key.SetValue("DisplayVersion", AppVersion);
            key.SetValue("VersionMajor", ver.Major, RegistryValueKind.DWord);
            key.SetValue("VersionMinor", ver.Minor, RegistryValueKind.DWord);
            key.SetValue("Publisher", "BT-Native Project");
            key.SetValue("Comments", "多机 SSH 终端 · SFTP · 宝塔面板工作台");
            key.SetValue("InstallLocation", targetDir);
            key.SetValue("DisplayIcon", installedExe + ",0");
            key.SetValue("UninstallString", "\"" + uninstallExe + "\"");
            key.SetValue("QuietUninstallString", "\"" + uninstallExe + "\" /S");
            key.SetValue("URLInfoAbout", ProjectUrl);
            key.SetValue("HelpLink", ProjectUrl + "/issues");
            key.SetValue("InstallDate", DateTime.Now.ToString("yyyyMMdd"));
            key.SetValue("EstimatedSize", (int)Math.Max(1, totalBytes / 1024), RegistryValueKind.DWord);
            key.SetValue("NoModify", 1, RegistryValueKind.DWord);
            key.SetValue("NoRepair", 1, RegistryValueKind.DWord);
        }
    }

    private static void WriteAppPathsRegistry(RegistryKey root, string targetDir, string installedExe) {
        using (RegistryKey key = root.CreateSubKey(AppPathsSubKey)) {
            if (key == null) return;
            key.SetValue("", installedExe);
            key.SetValue("Path", targetDir);
        }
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
    private readonly ExistingInstallInfo existing;
    private readonly long requiredBytes;
    private readonly TextBox txtDir;
    private readonly Label lblSpace;
    private readonly Button btnBrowse;
    private readonly CheckBox chkDesktop;
    private readonly CheckBox chkStartMenu;
    private readonly CheckBox chkAutoStart;
    private readonly CheckBox chkLaunch;
    private readonly ProgressBar progressBar;
    private readonly Label lblStatus;
    private readonly Button btnInstall;
    private readonly Button btnCancel;
    private readonly bool elevatedAttempted;
    private bool installing = false;
    private bool completed = false;
    private string installedDirFinal = "";

    public SetupForm(ExistingInstallInfo existing, InstallOptions initialOpts) {
        this.existing = existing;
        this.elevatedAttempted = initialOpts.ElevatedAttempted;
        this.requiredBytes = SetupEngine.GetPayloadUncompressedBytes();

        string actionLabel = "立即安装";
        string headerTitle = "BT-Native v" + SetupEngine.AppVersion + " (64-bit)";
        string bannerText = "未检测到已安装版本，将执行全新安装。";
        Color bannerBg = Color.FromArgb(241, 245, 249);
        Color bannerFg = Color.FromArgb(51, 65, 85);

        if (existing.Found) {
            int cmp = SetupEngine.CompareVersions(SetupEngine.AppVersion, existing.Version);
            string dateStr = SetupEngine.FormatInstallDate(existing.InstallDate);
            string verPart = string.IsNullOrEmpty(existing.Version) ? "未知版本" : ("v" + existing.Version);
            if (!string.IsNullOrEmpty(dateStr)) verPart += " · " + dateStr;
            if (cmp > 0) {
                actionLabel = "立即升级";
                headerTitle = "升级 BT-Native 到 v" + SetupEngine.AppVersion;
                bannerText = "检测到已安装 " + verPart + "（" + existing.InstallDir + "），将升级并保留全部数据与缓存。";
            } else if (cmp == 0) {
                actionLabel = "覆盖升级";
                headerTitle = "覆盖升级 / 修复 BT-Native v" + SetupEngine.AppVersion;
                bannerText = "检测到已安装同版本 " + verPart + "（" + existing.InstallDir + "），将覆盖更新并保留全部数据与缓存。";
            } else {
                actionLabel = "降级安装";
                headerTitle = "安装 BT-Native v" + SetupEngine.AppVersion;
                bannerText = "检测到已安装更高版本 " + verPart + "（" + existing.InstallDir + "），继续将覆盖为 v" + SetupEngine.AppVersion + "。";
            }
            bannerBg = Color.FromArgb(239, 246, 255);
            bannerFg = Color.FromArgb(30, 64, 175);
        }

        string webviewVer = SetupEngine.DetectWebView2Version();
        int extraNoticeH = string.IsNullOrEmpty(webviewVer) ? 24 : 0;

        this.Text = "BT-Native v" + SetupEngine.AppVersion + " 安装向导";
        this.AutoScaleMode = AutoScaleMode.Dpi;
        this.AutoScaleDimensions = new SizeF(96f, 96f);
        this.StartPosition = FormStartPosition.CenterScreen;
        this.FormBorderStyle = FormBorderStyle.FixedDialog;
        this.MaximizeBox = false;
        this.ClientSize = new Size(588, 466 + extraNoticeH);
        this.BackColor = Color.FromArgb(248, 250, 252);
        this.Font = new Font("Microsoft YaHei UI", 9.0f, FontStyle.Regular);
        try {
            this.Icon = Icon.ExtractAssociatedIcon(Assembly.GetExecutingAssembly().Location);
        } catch { }

        // Header banner
        Panel header = new Panel();
        header.Dock = DockStyle.Top;
        header.Height = 82;
        header.BackColor = Color.FromArgb(17, 21, 28);

        PictureBox picIcon = new PictureBox();
        picIcon.Bounds = new Rectangle(24, 17, 48, 48);
        picIcon.SizeMode = PictureBoxSizeMode.StretchImage;
        if (this.Icon != null) picIcon.Image = this.Icon.ToBitmap();
        header.Controls.Add(picIcon);

        Label lblTitle = new Label();
        lblTitle.Text = headerTitle;
        lblTitle.Font = new Font("Microsoft YaHei UI", 12.5f, FontStyle.Bold);
        lblTitle.ForeColor = Color.FromArgb(241, 245, 249);
        lblTitle.AutoSize = true;
        lblTitle.Location = new Point(86, 17);
        header.Controls.Add(lblTitle);

        Label lblSub = new Label();
        lblSub.Text = "GPU 硬件加速多机 SSH 终端 · SFTP 文件管理 · 宝塔面板工作台";
        lblSub.Font = new Font("Microsoft YaHei UI", 8.8f, FontStyle.Regular);
        lblSub.ForeColor = Color.FromArgb(148, 163, 184);
        lblSub.AutoSize = true;
        lblSub.Location = new Point(88, 46);
        header.Controls.Add(lblSub);
        this.Controls.Add(header);

        // Detection info bar
        Panel infoBar = new Panel();
        infoBar.Bounds = new Rectangle(24, 96, 540, 40);
        infoBar.BackColor = bannerBg;
        Label lblBanner = new Label();
        lblBanner.Text = bannerText;
        lblBanner.ForeColor = bannerFg;
        lblBanner.AutoSize = false;
        lblBanner.AutoEllipsis = true;
        lblBanner.Bounds = new Rectangle(12, 6, 516, 28);
        lblBanner.TextAlign = ContentAlignment.MiddleLeft;
        infoBar.Controls.Add(lblBanner);
        this.Controls.Add(infoBar);

        int y = 150;
        if (extraNoticeH > 0) {
            Label lblWvWarn = new Label();
            lblWvWarn.Text = "提示：未检测到 WebView2 运行时，内嵌宝塔面板功能需要安装 Microsoft Edge WebView2。";
            lblWvWarn.ForeColor = Color.FromArgb(180, 83, 9);
            lblWvWarn.AutoSize = false;
            lblWvWarn.Bounds = new Rectangle(26, y, 536, 20);
            this.Controls.Add(lblWvWarn);
            y += extraNoticeH;
        }

        // Install directory section
        Label lblDir = new Label();
        lblDir.Text = "目标安装位置:";
        lblDir.Font = new Font("Microsoft YaHei UI", 9.0f, FontStyle.Bold);
        lblDir.ForeColor = Color.FromArgb(30, 41, 59);
        lblDir.AutoSize = true;
        lblDir.Location = new Point(26, y);
        this.Controls.Add(lblDir);

        txtDir = new TextBox();
        txtDir.Bounds = new Rectangle(26, y + 24, 444, 27);
        txtDir.Text = initialOpts.TargetDir;
        txtDir.TextChanged += (s, e) => UpdateDiskSpaceLabel();
        this.Controls.Add(txtDir);

        btnBrowse = new Button();
        btnBrowse.Text = "浏览...";
        btnBrowse.Bounds = new Rectangle(478, y + 22, 86, 29);
        btnBrowse.FlatStyle = FlatStyle.System;
        btnBrowse.Click += OnBrowseClick;
        this.Controls.Add(btnBrowse);

        lblSpace = new Label();
        lblSpace.AutoSize = false;
        lblSpace.Bounds = new Rectangle(26, y + 55, 536, 18);
        this.Controls.Add(lblSpace);

        // Options section
        int optY = y + 84;
        chkDesktop = new CheckBox();
        chkDesktop.Text = "创建桌面快捷方式 (BT-Native)";
        chkDesktop.Checked = initialOpts.CreateDesktopShortcut;
        chkDesktop.AutoSize = true;
        chkDesktop.Location = new Point(28, optY);
        this.Controls.Add(chkDesktop);

        chkStartMenu = new CheckBox();
        chkStartMenu.Text = "创建开始菜单程序组与卸载快捷方式";
        chkStartMenu.Checked = initialOpts.CreateStartMenuShortcut;
        chkStartMenu.AutoSize = true;
        chkStartMenu.Location = new Point(28, optY + 28);
        this.Controls.Add(chkStartMenu);

        chkAutoStart = new CheckBox();
        chkAutoStart.Text = "开机自动启动 BT-Native";
        chkAutoStart.Checked = initialOpts.EnableAutoStart;
        chkAutoStart.AutoSize = true;
        chkAutoStart.Location = new Point(28, optY + 56);
        this.Controls.Add(chkAutoStart);

        chkLaunch = new CheckBox();
        chkLaunch.Text = existing.Found ? "完成后立即启动 BT-Native" : "安装完成后立即启动 BT-Native";
        chkLaunch.Checked = initialOpts.LaunchAfterInstall;
        chkLaunch.AutoSize = true;
        chkLaunch.Location = new Point(28, optY + 84);
        this.Controls.Add(chkLaunch);

        // Progress & status
        int progY = optY + 122;
        lblStatus = new Label();
        lblStatus.Text = "准备就绪，点击「" + actionLabel + "」开始部署。";
        lblStatus.ForeColor = Color.FromArgb(71, 85, 105);
        lblStatus.AutoSize = false;
        lblStatus.AutoEllipsis = true;
        lblStatus.Bounds = new Rectangle(26, progY, 536, 20);
        this.Controls.Add(lblStatus);

        progressBar = new ProgressBar();
        progressBar.Bounds = new Rectangle(26, progY + 24, 538, 18);
        progressBar.Minimum = 0;
        progressBar.Maximum = 100;
        progressBar.Value = 0;
        this.Controls.Add(progressBar);

        // Footer buttons
        int btnY = progY + 58;
        btnInstall = new Button();
        btnInstall.Text = actionLabel;
        btnInstall.Bounds = new Rectangle(356, btnY, 110, 34);
        btnInstall.BackColor = Color.FromArgb(37, 99, 235);
        btnInstall.ForeColor = Color.White;
        btnInstall.FlatStyle = FlatStyle.Flat;
        btnInstall.FlatAppearance.BorderSize = 0;
        btnInstall.Click += OnInstallClick;
        this.Controls.Add(btnInstall);

        btnCancel = new Button();
        btnCancel.Text = "取消";
        btnCancel.Bounds = new Rectangle(474, btnY, 90, 34);
        btnCancel.FlatStyle = FlatStyle.System;
        btnCancel.Click += (s, e) => {
            if (!installing) this.Close();
        };
        this.Controls.Add(btnCancel);

        this.AcceptButton = btnInstall;
        this.CancelButton = btnCancel;
        this.FormClosing += (s, e) => {
            if (installing) {
                e.Cancel = true;
                MessageBox.Show(this, "正在写入安装文件，请等待当前步骤完成。", "提示", MessageBoxButtons.OK, MessageBoxIcon.Information);
            }
        };

        UpdateDiskSpaceLabel();
    }

    private void UpdateDiskSpaceLabel() {
        string norm;
        string err;
        if (!SetupEngine.ValidateTargetDir(txtDir.Text, out norm, out err)) {
            lblSpace.ForeColor = Color.FromArgb(220, 38, 38);
            lblSpace.Text = err;
            return;
        }
        long free = SetupEngine.GetAvailableDiskBytes(norm);
        long need = requiredBytes + SetupEngine.FreeSpaceBufferBytes;
        if (free < 0) {
            lblSpace.ForeColor = Color.FromArgb(100, 116, 139);
            lblSpace.Text = "所需空间: 约 " + SetupEngine.FormatBytes(requiredBytes) + "（含缓存建议 " + SetupEngine.FormatBytes(need) + "）";
        } else if (free < need) {
            lblSpace.ForeColor = Color.FromArgb(220, 38, 38);
            lblSpace.Text = string.Format(
                "空间不足：需要 {0}，目标盘仅剩 {1}",
                SetupEngine.FormatBytes(need),
                SetupEngine.FormatBytes(free)
            );
        } else {
            lblSpace.ForeColor = Color.FromArgb(100, 116, 139);
            lblSpace.Text = string.Format(
                "所需空间: 约 {0}  ·  目标盘可用空间: {1}",
                SetupEngine.FormatBytes(requiredBytes),
                SetupEngine.FormatBytes(free)
            );
        }
    }

    private void OnBrowseClick(object sender, EventArgs e) {
        using (FolderBrowserDialog fbd = new FolderBrowserDialog()) {
            fbd.Description = "选择 BT-Native 安装目录";
            string cur = txtDir.Text.Trim();
            if (Directory.Exists(cur)) fbd.SelectedPath = cur;
            if (fbd.ShowDialog(this) == DialogResult.OK) {
                string chosen = fbd.SelectedPath.TrimEnd('\\');
                bool alreadyNamed = string.Equals(Path.GetFileName(chosen), "BT-Native", StringComparison.OrdinalIgnoreCase);
                bool hasExistingExe = File.Exists(Path.Combine(chosen, SetupEngine.ExeName));
                if (!alreadyNamed && !hasExistingExe) {
                    chosen = Path.Combine(chosen, "BT-Native");
                }
                txtDir.Text = chosen;
            }
        }
    }

    private void SetControlsEnabled(bool enabled) {
        txtDir.Enabled = enabled;
        btnBrowse.Enabled = enabled;
        chkDesktop.Enabled = enabled;
        chkStartMenu.Enabled = enabled;
        chkAutoStart.Enabled = enabled;
        chkLaunch.Enabled = enabled;
        btnInstall.Enabled = enabled;
        btnCancel.Enabled = enabled;
    }

    private void OnInstallClick(object sender, EventArgs e) {
        if (completed) {
            if (chkLaunch.Checked) {
                string exePath = Path.Combine(installedDirFinal, SetupEngine.ExeName);
                if (File.Exists(exePath)) {
                    ProcessStartInfo psi = new ProcessStartInfo(exePath);
                    psi.WorkingDirectory = installedDirFinal;
                    psi.UseShellExecute = true;
                    Process.Start(psi);
                }
            }
            this.Close();
            return;
        }

        string normDir;
        string valErr;
        if (!SetupEngine.ValidateTargetDir(txtDir.Text, out normDir, out valErr)) {
            MessageBox.Show(this, valErr, "路径无效", MessageBoxButtons.OK, MessageBoxIcon.Warning);
            return;
        }
        txtDir.Text = normDir;

        if (existing.Found && !string.IsNullOrEmpty(existing.InstallDir) &&
            !string.Equals(normDir, existing.InstallDir, StringComparison.OrdinalIgnoreCase)) {
            DialogResult dr = MessageBox.Show(
                this,
                "检测到 BT-Native 已安装在:\n" + existing.InstallDir + "\n\n本次将改用新目录:\n" + normDir + "\n\n系统安装记录与快捷方式将更新到新目录（旧目录文件不会自动删除）。是否继续？",
                "安装目录变更提示",
                MessageBoxButtons.YesNo,
                MessageBoxIcon.Question
            );
            if (dr != DialogResult.Yes) return;
        }

        InstallOptions opts = new InstallOptions();
        opts.TargetDir = normDir;
        opts.CreateDesktopShortcut = chkDesktop.Checked;
        opts.CreateStartMenuShortcut = chkStartMenu.Checked;
        opts.EnableAutoStart = chkAutoStart.Checked;
        opts.LaunchAfterInstall = chkLaunch.Checked;
        opts.UpdateMachineHive = existing.FoundInMachineHive;
        opts.IsSilent = false;
        opts.ElevatedAttempted = elevatedAttempted;
        opts.PreviousInstallDir = existing.InstallDir;

        if (!SetupEngine.CanWriteToDirectory(normDir)) {
            if (!SetupEngine.IsAdministrator() && !elevatedAttempted) {
                DialogResult elev = MessageBox.Show(
                    this,
                    "目标目录需要管理员权限才能写入:\n" + normDir + "\n\n是否以管理员身份重新启动安装向导？",
                    "需要管理员权限",
                    MessageBoxButtons.YesNo,
                    MessageBoxIcon.Warning
                );
                if (elev == DialogResult.Yes && SetupEngine.RelaunchElevated(opts)) {
                    this.Close();
                    return;
                }
            } else {
                MessageBox.Show(this, "无法写入目标安装目录:\n" + normDir + "\n\n请检查目录权限或更换其他位置。", "权限不足", MessageBoxButtons.OK, MessageBoxIcon.Error);
            }
            return;
        }

        List<Process> running = SetupEngine.FindRunningAppProcesses();
        if (running.Count > 0) {
            foreach (Process p in running) p.Dispose();
            DialogResult closeDr = MessageBox.Show(
                this,
                "检测到 BT-Native 正在运行，需要先关闭程序才能覆盖更新文件。\n\n是否立即关闭并继续？",
                "程序正在运行",
                MessageBoxButtons.YesNo,
                MessageBoxIcon.Question
            );
            if (closeDr != DialogResult.Yes) return;
        }

        installing = true;
        SetControlsEnabled(false);

        Thread worker = new Thread(() => {
            try {
                SetupEngine.PerformInstall(opts, (pct, msg) => {
                    this.BeginInvoke((Action)(() => {
                        progressBar.Value = Math.Min(100, Math.Max(0, pct));
                        lblStatus.Text = msg;
                    }));
                });
                this.BeginInvoke((Action)(() => {
                    installing = false;
                    completed = true;
                    installedDirFinal = opts.TargetDir;
                    btnInstall.Text = "完成";
                    btnInstall.Enabled = true;
                    chkLaunch.Enabled = true;
                    lblStatus.ForeColor = Color.FromArgb(22, 163, 74);
                    lblStatus.Text = "BT-Native v" + SetupEngine.AppVersion + " 部署成功！点击「完成」退出。";
                }));
            } catch (Exception ex) {
                this.BeginInvoke((Action)(() => {
                    installing = false;
                    SetControlsEnabled(true);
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

        bool silent = false;
        bool elevated = false;
        string customDir = null;
        bool? desktopOpt = null;
        bool? startMenuOpt = null;
        bool? autoStartOpt = null;
        bool? launchOpt = null;

        foreach (string a in args) {
            if (string.Equals(a, "/S", StringComparison.OrdinalIgnoreCase) ||
                string.Equals(a, "--silent", StringComparison.OrdinalIgnoreCase)) {
                silent = true;
            } else if (string.Equals(a, "--elevated", StringComparison.OrdinalIgnoreCase)) {
                elevated = true;
            } else if (string.Equals(a, "--no-shortcuts", StringComparison.OrdinalIgnoreCase)) {
                desktopOpt = false;
                startMenuOpt = false;
            } else if (string.Equals(a, "--no-desktop", StringComparison.OrdinalIgnoreCase)) {
                desktopOpt = false;
            } else if (string.Equals(a, "--no-startmenu", StringComparison.OrdinalIgnoreCase)) {
                startMenuOpt = false;
            } else if (string.Equals(a, "--autostart", StringComparison.OrdinalIgnoreCase)) {
                autoStartOpt = true;
            } else if (string.Equals(a, "--no-autostart", StringComparison.OrdinalIgnoreCase)) {
                autoStartOpt = false;
            } else if (string.Equals(a, "--launch", StringComparison.OrdinalIgnoreCase)) {
                launchOpt = true;
            } else if (string.Equals(a, "--no-launch", StringComparison.OrdinalIgnoreCase)) {
                launchOpt = false;
            } else if (a.StartsWith("--dir=", StringComparison.OrdinalIgnoreCase)) {
                customDir = a.Substring(6).Trim('"');
            } else if (string.Equals(a, "--help", StringComparison.OrdinalIgnoreCase) ||
                       string.Equals(a, "/?", StringComparison.OrdinalIgnoreCase)) {
                MessageBox.Show(
                    "用法:\n  BT-Native-Setup.exe [/S|--silent] [--dir=<路径>] [--no-shortcuts] [--no-desktop] [--no-startmenu] [--autostart|--no-autostart] [--launch|--no-launch]",
                    "BT-Native 安装参数",
                    MessageBoxButtons.OK,
                    MessageBoxIcon.Information
                );
                return 0;
            }
        }

        bool createdNew;
        using (Mutex mutex = new Mutex(true, @"Local\BT-Native-Setup-Mutex", out createdNew)) {
            if (!createdNew) {
                if (!silent) {
                    MessageBox.Show("BT-Native 安装向导已经在运行中。", "提示", MessageBoxButtons.OK, MessageBoxIcon.Information);
                }
                return 0;
            }

            ExistingInstallInfo existing = SetupEngine.DetectExistingInstall();

            InstallOptions opts = new InstallOptions();
            opts.TargetDir = !string.IsNullOrEmpty(customDir)
                ? customDir
                : (existing.Found ? existing.InstallDir : SetupEngine.GetDefaultInstallDir());
            opts.CreateDesktopShortcut = desktopOpt.HasValue ? desktopOpt.Value : (existing.Found ? existing.HasDesktopShortcut : true);
            opts.CreateStartMenuShortcut = startMenuOpt.HasValue ? startMenuOpt.Value : (existing.Found ? existing.HasStartMenuShortcut : true);
            opts.EnableAutoStart = autoStartOpt.HasValue ? autoStartOpt.Value : (existing.Found ? existing.HasAutoStart : false);
            opts.LaunchAfterInstall = launchOpt.HasValue ? launchOpt.Value : !silent;
            opts.UpdateMachineHive = existing.FoundInMachineHive;
            opts.IsSilent = silent;
            opts.ElevatedAttempted = elevated;
            opts.PreviousInstallDir = existing.InstallDir;

            if (silent) {
                string norm;
                string err;
                if (!SetupEngine.ValidateTargetDir(opts.TargetDir, out norm, out err)) {
                    Console.Error.WriteLine("Invalid target dir: " + err);
                    return 2;
                }
                opts.TargetDir = norm;
                if (!SetupEngine.CanWriteToDirectory(norm)) {
                    if (!SetupEngine.IsAdministrator() && !elevated && SetupEngine.RelaunchElevated(opts)) {
                        return 0;
                    }
                    Console.Error.WriteLine("Directory not writable: " + norm);
                    return 2;
                }
                try {
                    SetupEngine.PerformInstall(opts, (p, m) => { });
                    if (opts.LaunchAfterInstall) {
                        string exePath = Path.Combine(opts.TargetDir, SetupEngine.ExeName);
                        if (File.Exists(exePath)) {
                            ProcessStartInfo psi = new ProcessStartInfo(exePath);
                            psi.WorkingDirectory = opts.TargetDir;
                            psi.UseShellExecute = true;
                            Process.Start(psi);
                        }
                    }
                    return 0;
                } catch (Exception ex) {
                    Console.Error.WriteLine("Silent install failed: " + ex.Message);
                    return 1;
                }
            }

            Application.Run(new SetupForm(existing, opts));
            return 0;
        }
    }
}
'@

    $SetupCode = $SetupTemplate.Replace("__VERSION__", $Version)
    $SetupCs = Join-Path $StageDir "Setup.cs"
    $SetupExe = Join-Path $DistDir "BT-Native-Setup-v$Version-x64.exe"
    if (Test-Path $SetupExe) { Remove-Item -Force $SetupExe }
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

    $SumsPath = Join-Path $DistDir "SHA256SUMS.txt"
    $sumLines = @()
    foreach ($artifact in @($SetupExe, $PortableZip)) {
        $hash = (Get-FileHash -Path $artifact -Algorithm SHA256).Hash.ToLowerInvariant()
        $name = [System.IO.Path]::GetFileName($artifact)
        $sumLines += "$hash  $name"
    }
    Set-Content -Path $SumsPath -Value $sumLines -Encoding ASCII

    Write-Host ""
    Write-Host "=========================================================" -ForegroundColor Green
    Write-Host " Official Packages Ready:" -ForegroundColor Green
    Get-Item $SetupExe, $PortableZip, $SumsPath | ForEach-Object {
        $mb = [Math]::Round($_.Length / 1MB, 2)
        Write-Host ("  - {0} ({1} MB)" -f $_.FullName, $mb) -ForegroundColor Green
    }
    Write-Host "=========================================================" -ForegroundColor Green
} finally {
    if (Test-Path $StageDir) {
        Remove-Item -Recurse -Force $StageDir -ErrorAction SilentlyContinue
    }
}
