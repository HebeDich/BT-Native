# Compile GPUI D3D11 HLSL shaders on Windows using the built-in D3DCompiler_47.dll
# (no Visual Studio or Windows SDK fxc.exe required).
param(
    [string]$HlslPath = "",
    [string]$OutDir = "assets/shaders/d3d11"
)

$ErrorActionPreference = "Stop"

if (-not $HlslPath) {
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE ".cargo" }
    $found = Get-ChildItem -Path (Join-Path $cargoHome "registry\src") -Filter "shaders.hlsl" -Recurse -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -like "*gpui_renderer_d3d11*" } |
        Select-Object -First 1
    if ($found) {
        $HlslPath = $found.FullName
    }
}

if (-not $HlslPath -or -not (Test-Path $HlslPath)) {
    throw "Could not locate gpui_renderer_d3d11/src/shaders.hlsl. Run 'cargo fetch' first or pass -HlslPath."
}

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$OutDir = (Resolve-Path $OutDir).Path

$code = @"
using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;

public static class D3DShaderCompiler {
    [DllImport("D3DCompiler_47.dll", CallingConvention = CallingConvention.StdCall)]
    private static extern int D3DCompile(
        byte[] pSrcData,
        UIntPtr SrcDataSize,
        [MarshalAs(UnmanagedType.LPStr)] string pSourceName,
        IntPtr pDefines,
        IntPtr pInclude,
        [MarshalAs(UnmanagedType.LPStr)] string pEntrypoint,
        [MarshalAs(UnmanagedType.LPStr)] string pTarget,
        uint Flags1,
        uint Flags2,
        out IntPtr ppCode,
        out IntPtr ppErrorMsgs
    );

    [UnmanagedFunctionPointer(CallingConvention.StdCall)]
    private delegate IntPtr GetBufferPointerDelegate(IntPtr self);

    [UnmanagedFunctionPointer(CallingConvention.StdCall)]
    private delegate UIntPtr GetBufferSizeDelegate(IntPtr self);

    [UnmanagedFunctionPointer(CallingConvention.StdCall)]
    private delegate uint ReleaseDelegate(IntPtr self);

    private static byte[] ReadBlobAndRelease(IntPtr blob) {
        if (blob == IntPtr.Zero) return new byte[0];
        try {
            IntPtr vtable = Marshal.ReadIntPtr(blob);
            // IUnknown: 0=QI, 1=AddRef, 2=Release; ID3DBlob: 3=GetBufferPointer, 4=GetBufferSize
            IntPtr getPtrAddr = Marshal.ReadIntPtr(vtable, 3 * IntPtr.Size);
            IntPtr getSizeAddr = Marshal.ReadIntPtr(vtable, 4 * IntPtr.Size);
            var getPtr = Marshal.GetDelegateForFunctionPointer<GetBufferPointerDelegate>(getPtrAddr);
            var getSize = Marshal.GetDelegateForFunctionPointer<GetBufferSizeDelegate>(getSizeAddr);
            IntPtr dataPtr = getPtr(blob);
            int size = checked((int)getSize(blob).ToUInt64());
            byte[] buf = new byte[size];
            if (size > 0) Marshal.Copy(dataPtr, buf, 0, size);
            return buf;
        } finally {
            IntPtr vtable = Marshal.ReadIntPtr(blob);
            IntPtr relAddr = Marshal.ReadIntPtr(vtable, 2 * IntPtr.Size);
            var rel = Marshal.GetDelegateForFunctionPointer<ReleaseDelegate>(relAddr);
            rel(blob);
        }
    }

    public static void CompileToFile(string hlslPath, string entryPoint, string target, string outPath) {
        byte[] src = File.ReadAllBytes(hlslPath);
        IntPtr codeBlob;
        IntPtr errBlob;
        // D3DCOMPILE_OPTIMIZATION_LEVEL3 = (1 << 15)
        uint flags1 = 1u << 15;
        int hr = D3DCompile(src, (UIntPtr)src.Length, hlslPath, IntPtr.Zero, IntPtr.Zero,
            entryPoint, target, flags1, 0, out codeBlob, out errBlob);
        if (hr != 0) {
            byte[] errBytes = ReadBlobAndRelease(errBlob);
            if (codeBlob != IntPtr.Zero) ReadBlobAndRelease(codeBlob);
            string msg = Encoding.UTF8.GetString(errBytes);
            throw new Exception(string.Format("D3DCompile failed for {0} ({1}), hr=0x{2:X8}: {3}", entryPoint, target, hr, msg));
        }
        if (errBlob != IntPtr.Zero) ReadBlobAndRelease(errBlob);
        byte[] bytecode = ReadBlobAndRelease(codeBlob);
        File.WriteAllBytes(outPath, bytecode);
    }
}
"@

Add-Type -TypeDefinition $code -Language CSharp

$modules = @(
    "quad",
    "opaque_quad",
    "shadow",
    "path_tile",
    "underline",
    "monochrome_sprite",
    "subpixel_sprite",
    "polychrome_sprite"
)
$stages = @(
    @{ entry = "vertex"; suffix = "vs" },
    @{ entry = "fragment"; suffix = "ps" }
)

foreach ($m in $modules) {
    foreach ($s in $stages) {
        $entry = "${m}_$($s.entry)"
        $target = "$($s.suffix)_4_1"
        $outFile = Join-Path $OutDir "${m}_$($s.suffix).cso"
        [D3DShaderCompiler]::CompileToFile($HlslPath, $entry, $target, $outFile)
    }
}

# Compute line-ending-independent SHA-256 matching gpui_renderer_d3d11/build.rs
$rawBytes = [System.IO.File]::ReadAllBytes($HlslPath)
$normList = New-Object System.Collections.Generic.List[byte] ($rawBytes.Length)
foreach ($b in $rawBytes) {
    if ($b -ne 13) { $normList.Add($b) }
}
$sha = [System.Security.Cryptography.SHA256]::Create()
$hashBytes = $sha.ComputeHash($normList.ToArray())
$digest = ([System.BitConverter]::ToString($hashBytes) -replace '-', '').ToLowerInvariant()
[System.IO.File]::WriteAllText((Join-Path $OutDir "shaders.sha256"), "$digest`n")

Write-Output "Compiled 16 D3D11 shaders to $OutDir (digest=$digest)"
