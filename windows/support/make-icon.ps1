# Builds app/icons/icon.ico (and icon.png for the tray) from the Mac app's Support/AppIcon.png.
# Usage: powershell -File support/make-icon.ps1
Add-Type -AssemblyName System.Drawing
$root = Split-Path -Parent $PSScriptRoot
$source = Join-Path (Split-Path -Parent $root) "Support\AppIcon.png"
$outDir = Join-Path $root "app\icons"
New-Item -ItemType Directory -Force $outDir | Out-Null
$image = [System.Drawing.Image]::FromFile($source)
$sizes = 16, 20, 24, 32, 40, 48, 64, 128, 256
$entries = @()
foreach ($size in $sizes) {
    $bitmap = New-Object System.Drawing.Bitmap $size, $size, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bitmap)
    $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality
    $g.DrawImage($image, 0, 0, $size, $size)
    $g.Dispose()
    $stream = New-Object System.IO.MemoryStream
    $bitmap.Save($stream, [System.Drawing.Imaging.ImageFormat]::Png)
    if ($size -eq 32) { $bitmap.Save((Join-Path $outDir "tray.png"), [System.Drawing.Imaging.ImageFormat]::Png) }
    if ($size -eq 256) { $bitmap.Save((Join-Path $outDir "icon.png"), [System.Drawing.Imaging.ImageFormat]::Png) }
    $bitmap.Dispose()
    $entries += , @($size, $stream.ToArray())
}
$image.Dispose()
$out = New-Object System.IO.MemoryStream
$w = New-Object System.IO.BinaryWriter $out
$w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]$entries.Count)
$offset = 6 + 16 * $entries.Count
foreach ($e in $entries) {
    $size = $e[0]; $bytes = $e[1]
    $dim = if ($size -ge 256) { 0 } else { $size }
    $w.Write([byte]$dim); $w.Write([byte]$dim); $w.Write([byte]0); $w.Write([byte]0)
    $w.Write([uint16]1); $w.Write([uint16]32)
    $w.Write([uint32]$bytes.Length); $w.Write([uint32]$offset)
    $offset += $bytes.Length
}
foreach ($e in $entries) { $w.Write([byte[]]$e[1]) }
$w.Flush()
[System.IO.File]::WriteAllBytes((Join-Path $outDir "icon.ico"), $out.ToArray())
Write-Output "Wrote $(Join-Path $outDir 'icon.ico') ($($out.Length) bytes)"
