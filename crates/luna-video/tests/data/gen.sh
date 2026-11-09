#!/bin/bash
# Encodes the sample videos and their reference decodes.
set -e
cd "$(dirname "$0")"
F="ffmpeg -hide_banner -loglevel error -y"
$F -f lavfi -i testsrc2=size=120x68:rate=12:duration=3 -f lavfi -i sine=frequency=440:sample_rate=11025:duration=3 \
  -c:v libtheora -q:v 6 -g 12 -pix_fmt yuv420p -c:a libvorbis -ac 1 -q:a 2 a420.ogv
$F -f lavfi -i testsrc2=size=64x48:rate=10:duration=1.2 -c:v libtheora -q:v 5 -g 6 -pix_fmt yuv422p a422.ogv
$F -f lavfi -i testsrc2=size=64x48:rate=10:duration=1.2 -c:v libtheora -q:v 5 -g 6 -pix_fmt yuv444p a444.ogv
for f in a420 a422 a444; do
  $F -i $f.ogv -map 0:v -fps_mode passthrough -f framecrc $f.framecrc
  ffprobe -v error -select_streams v -show_entries packet=size,flags -of csv=p=0 $f.ogv > $f.packets
done
$F -i a420.ogv -map 0:a -f s16le a420.pcm
ffprobe -v error -show_streams a420.ogv > a420.streams
ls -la
