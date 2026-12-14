#Requires -Version 7.0
Add-Type -AssemblyName System.Drawing
$root=Split-Path $PSScriptRoot -Parent
function New-RoundedPath($x,$y,$w,$h,$r) {
    $p=[Drawing.Drawing2D.GraphicsPath]::new()
    $d=$r*2
    $p.AddArc($x,$y,$d,$d,180,90)
    $p.AddArc(($x+$w-$d),$y,$d,$d,270,90)
    $p.AddArc(($x+$w-$d),($y+$h-$d),$d,$d,0,90)
    $p.AddArc($x,($y+$h-$d),$d,$d,90,90)
    $p.CloseFigure()
    return $p
}
function Convert-PointList([int[]]$coordinates) {
    for($i=0;$i -lt $coordinates.Count;$i+=2){[Drawing.Point]::new($coordinates[$i],$coordinates[$i+1])}
}
$images=@{}
$sizes=16,24,32,48,64,128,256
foreach($n in $sizes){
    $b=[Drawing.Bitmap]::new($n,$n)
    $g=[Drawing.Graphics]::FromImage($b)
    $g.SmoothingMode='AntiAlias'
    $g.ScaleTransform(($n/256),($n/256))
    $tile=New-RoundedPath 5 5 246 246 61
    $bg=[Drawing.Drawing2D.LinearGradientBrush]::new([Drawing.Rectangle]::new(0,0,256,256),[Drawing.Color]::FromArgb(38,70,99),[Drawing.Color]::FromArgb(12,31,50),65)
    $g.FillPath($bg,$tile)
    $glow=[Drawing.SolidBrush]::new([Drawing.Color]::FromArgb(86,226,202))
    $rim=New-RoundedPath 38 53 139 103 16
    $pen=[Drawing.Pen]::new($glow,12)
    $g.DrawPath($pen,$rim)
    $front=New-RoundedPath 83 94 136 103 16
    $g.FillPath([Drawing.Brushes]::White,$front)
    $mask=[Drawing.Pen]::new([Drawing.Color]::FromArgb(24,47,69),7)
    $g.DrawPath($mask,$front)
    $g.FillPolygon($bg,[Drawing.Point[]](Convert-PointList @(122,123,184,144,157,153,147,178)))
    $memory=[IO.MemoryStream]::new()
    $b.Save($memory,[Drawing.Imaging.ImageFormat]::Png)
    $images[$n]=$memory.ToArray()
    foreach($o in @($memory,$g,$b,$mask,$bg,$glow,$tile,$rim,$pen,$front)){$o.Dispose()}
}
[IO.File]::WriteAllBytes("$root/assets/litecua.png",$images[256])
$w=[IO.BinaryWriter]::new([IO.File]::Create("$root/assets/litecua.ico"))
try {
    $w.Write([uint16]0);$w.Write([uint16]1);$w.Write([uint16]$sizes.Count)
    $offset=6+16*$sizes.Count
    foreach($n in $sizes){
        $w.Write([byte]($n%256));$w.Write([byte]($n%256));$w.Write([uint16]0)
        $w.Write([uint16]1);$w.Write([uint16]32);$w.Write([int]$images[$n].Length);$w.Write([int]$offset)
        $offset+=$images[$n].Length
    }
    foreach($n in $sizes){$w.Write([byte[]]$images[$n])}
} finally {$w.Dispose()}
