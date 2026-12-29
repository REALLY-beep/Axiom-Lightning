# Rebuild the Windows resource using the two polygons from ui/lightning.svg.
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing.Common
$frames = [Collections.Generic.List[byte[]]]::new()
$sizes = @(16,20,24,32,40,48,64,128,256)
foreach($size in $sizes) {
    $bmp=[Drawing.Bitmap]::new($size,$size)
    $g=[Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode='AntiAlias'
    $g.ScaleTransform(($size/96.0),($size/96.0))
    $path=[Drawing.Drawing2D.GraphicsPath]::new()
    foreach($corner in @(@(0,0,180),@(58,0,270),@(58,58,0),@(0,58,90))) {
        $path.AddArc($corner[0],$corner[1],38,38,$corner[2],90)
    }
    $path.CloseFigure()
    $amber=[Drawing.SolidBrush]::new([Drawing.Color]::FromArgb(255,174,53))
    $ink=[Drawing.SolidBrush]::new([Drawing.Color]::FromArgb(21,21,21))
    $g.FillPath($amber,$path)
    foreach($shape in @('8,78 43,18 58,18 32,52 47,52 25,78','61,23 88,78 68,78 56,54 66,41 52,41')) {
        [Drawing.Point[]]$points=$shape.Split(' ') | ForEach-Object { $x,$y=$_.Split(',');[Drawing.Point]::new([int]$x,[int]$y) }
        $g.FillPolygon($ink,$points)
    }
    $stream=[IO.MemoryStream]::new()
    $bmp.Save($stream,[Drawing.Imaging.ImageFormat]::Png)
    $frames.Add($stream.ToArray())
    foreach($obj in $stream,$amber,$ink,$path,$g,$bmp){$obj.Dispose()}
}
$file=[IO.BinaryWriter]::new([IO.File]::Create((Join-Path $PSScriptRoot '../ui/lightning.ico')))
try {
    $file.Write([uint16]0);$file.Write([uint16]1);$file.Write([uint16]$frames.Count)
    $offset=6+16*$frames.Count
    for($i=0;$i -lt $frames.Count;$i++){
        $n=[byte]($sizes[$i] % 256)
        $file.Write($n);$file.Write($n);$file.Write([uint16]0)
        $file.Write([uint16]1);$file.Write([uint16]32)
        $file.Write([int]$frames[$i].Length);$file.Write([int]$offset)
        $offset+=$frames[$i].Length
    }
    foreach($frame in $frames){$file.Write($frame)}
} finally {$file.Dispose()}
