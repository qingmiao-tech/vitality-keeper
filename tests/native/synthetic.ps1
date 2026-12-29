[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Directory,
    [ValidateRange(5,1800)][double]$Seconds=90,
    [switch]$SingleClip,
    [ValidateSet('h264','hevc')][string]$Codec='h264'
)
$ErrorActionPreference='Stop'
if (!(Test-Path -LiteralPath $Directory)) { $null=New-Item -ItemType Directory -Path $Directory }
if (Get-ChildItem -LiteralPath $Directory -Force) { throw 'Use an empty directory for synthetic media' }
$font=Join-Path $env:WINDIR 'Fonts/consola.ttf'
if (!(Test-Path -LiteralPath $font)) {throw 'The timecode overlay requires Consolas'}
$font=$font.Replace('\','/').Replace(':','\:')
$encoder=if ($Codec -eq 'h264') {@('-c:v','libx264','-preset','veryfast')} else {@('-c:v','libx265','-preset','ultrafast','-x265-params','pools=1:frame-threads=1:log-level=error')}
foreach ($clip in @(@('A','0xDC3434'),@('B','0x37CE6F'),@('C','0x3654ED'))) {
    $id=$clip[0]
    if ($SingleClip -and $id -ne 'B') {continue}
    $color=$clip[1]
    $overlay="drawbox=x=0:y=0:w=iw:h=ih:c=$($color):t=fill,drawtext=fontfile='$font':text='$id %{n}':fontcolor=white:fontsize=78:x=(w-tw)/2:y=(h-th)/2"
    $path=Join-Path $Directory "$id.mp4"
    & ffmpeg -nostdin -n -hide_banner -loglevel error -f lavfi -i 'color=s=1280x720:r=30' -f lavfi -i 'anullsrc=channel_layout=stereo:sample_rate=48000' -t $Seconds -vf $overlay @encoder -threads 1 -pix_fmt yuv420p -g 60 -c:a aac -movflags +faststart $path
    if ($LASTEXITCODE -ne 0) {throw 'Could not create test clip'}
}
"Created numbered, silent $Codec fixtures at 1280x720, 30 fps, $Seconds seconds"
