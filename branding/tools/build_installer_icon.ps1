# Generate an NSIS-compatible ICO with uncompressed DIB frames (not PNG frames).
# Uses the approved brand PNG; does not draw or substitute a different logo.
param(
    [string]$Source = "$PSScriptRoot\..\..\assets\brand\vimora-256.png",
    [string]$Output = "$PSScriptRoot\..\..\assets\brand\vimora-installer.ico"
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
if (-not ('VimoraIconNative' -as [type])) {
    Add-Type 'using System; using System.Runtime.InteropServices; public static class VimoraIconNative { [DllImport("user32.dll")] public static extern bool DestroyIcon(IntPtr icon); }'
}
$image = [System.Drawing.Image]::FromFile($Source)
$frames = @()
try {
    foreach ($size in @(16, 20, 24, 32, 40, 48, 64, 128, 256)) {
        $bitmap = New-Object System.Drawing.Bitmap($size, $size)
        $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
        $handle = [IntPtr]::Zero
        $icon = $null
        $stream = New-Object System.IO.MemoryStream
        try {
            $graphics.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
            $graphics.DrawImage($image, 0, 0, $size, $size)
            $handle = $bitmap.GetHicon()
            $icon = [System.Drawing.Icon]::FromHandle($handle)
            $icon.Save($stream)
            $bytes = $stream.ToArray()
            $length = [BitConverter]::ToUInt32($bytes, 14)
            $offset = [BitConverter]::ToUInt32($bytes, 18)
            $data = New-Object byte[] $length
            [Array]::Copy($bytes, $offset, $data, 0, $length)
            if ([BitConverter]::ToUInt32($data, 0) -ne 40) { throw 'Expected an uncompressed BITMAPINFOHEADER icon frame' }
            $frames += ,@($size, $data)
        } finally {
            if ($icon) { $icon.Dispose() }
            if ($handle -ne [IntPtr]::Zero) { [void][VimoraIconNative]::DestroyIcon($handle) }
            $stream.Dispose(); $graphics.Dispose(); $bitmap.Dispose()
        }
    }
} finally { $image.Dispose() }
$stream = [System.IO.File]::Create($Output)
$writer = New-Object System.IO.BinaryWriter($stream)
try {
    $writer.Write([uint16]0); $writer.Write([uint16]1); $writer.Write([uint16]$frames.Count)
    $offset = 6 + 16 * $frames.Count
    foreach ($frame in $frames) {
        $dimension = $frame[0] % 256
        $writer.Write([byte]$dimension); $writer.Write([byte]$dimension)
        $writer.Write([byte]0); $writer.Write([byte]0)
        $writer.Write([uint16]1); $writer.Write([uint16]32)
        $writer.Write([uint32]$frame[1].Length); $writer.Write([uint32]$offset)
        $offset += $frame[1].Length
    }
    foreach ($frame in $frames) { $writer.Write([byte[]]$frame[1]) }
} finally { $writer.Dispose(); $stream.Dispose() }
Write-Host "Installer icon: $Output"
