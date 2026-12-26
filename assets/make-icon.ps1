# Original AeroBrowser artwork. Run with pwsh -STA -File assets/make-icon.ps1
using namespace System.Windows
using namespace System.Windows.Media
using namespace System.Windows.Media.Imaging
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName WindowsBase,PresentationCore,PresentationFramework
function New-Ramp([string]$a,[string]$b) {
    [LinearGradientBrush]::new([ColorConverter]::ConvertFromString($a),
        [ColorConverter]::ConvertFromString($b),[Point]::new(.28,0),[Point]::new(.74,1))
}
function Get-AeroFrame([int]$size) {
    $drawing = [DrawingVisual]::new()
    $ctx = $drawing.RenderOpen()
    $ctx.PushTransform([ScaleTransform]::new($size/256,$size/256))
    $sky = New-Ramp '#19D4F5' '#1646DF'
    $sky.GradientStops.Add([GradientStop]::new([ColorConverter]::ConvertFromString('#0985FC'),.52))
    $ctx.DrawEllipse($sky,$null,[Point]::new(128,128),124,124)
    # A rounded nose and two swept wings
    $ctx.DrawGeometry((New-Ramp '#FFFFFF' '#B5F1FF'),$null,[Geometry]::Parse(
        'M42,193 L111,57 Q117,44 129,44 Q141,44 147,57 L211,193 Q214,200 206,200 L178,200 Q173,200 171,194 L128,96 L88,189 Q83,200 72,200 L47,200 Q39,200 42,193 Z'))
    $ctx.DrawGeometry((New-Ramp '#FFFFFF' '#F1FFFF'),$null,[Geometry]::Parse(
        'M42,193 L111,57 Q117,44 129,44 Q141,44 147,57 L151,66 L128,96 L100,161 L216,98 Q222,95 218,101 Q155,168 76,198 Q70,200 63,200 L47,200 Q39,200 42,193 Z'))
    $ctx.Pop()
    $ctx.Close()
    $bmp = [RenderTargetBitmap]::new($size,$size,96,96,[PixelFormats]::Pbgra32)
    $bmp.Render($drawing)
    $encoder = [PngBitmapEncoder]::new()
    $encoder.Frames.Add([BitmapFrame]::Create($bmp))
    $buffer = [IO.MemoryStream]::new()
    $encoder.Save($buffer)
    return ,$buffer.ToArray()
}
$sizes = 16,24,32,48,64,128,256
$stream = [IO.MemoryStream]::new()
$ico = [IO.BinaryWriter]::new($stream)
$ico.Write([uint16]0)
$ico.Write([uint16]1)
$ico.Write([uint16]$sizes.Length)
$offset = 6 + 16 * $sizes.Length
$frames = @()
foreach ($size in $sizes) {
    $png = Get-AeroFrame $size
    $frames += ,$png
    $ico.Write([byte]($size % 256))
    $ico.Write([byte]($size % 256))
    $ico.Write([uint16]0)
    $ico.Write([uint16]1)
    $ico.Write([uint16]32)
    $ico.Write([int]$png.Length)
    $ico.Write([int]$offset)
    $offset += $png.Length
}
foreach ($frame in $frames) { $ico.Write($frame) }
[IO.File]::WriteAllBytes("$PSScriptRoot/AeroBrowser.ico",$stream.ToArray())
[IO.File]::WriteAllBytes("$PSScriptRoot/AeroBrowser.png",$frames[-1])
$ico.Dispose()
