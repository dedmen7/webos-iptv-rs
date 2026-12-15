#!/bin/sh
# Generate the same local-only media for the playback smoke test and benchmark.
set -eu
mkdir -p "${1:?Pass an output directory}"
cd "$1"
ffmpeg=${FFMPEG:-ffmpeg}
"$ffmpeg" -y -hide_banner -loglevel error -f lavfi -i testsrc2=size=640x360:rate=25 \
    -f lavfi -i sine=frequency=440:sample_rate=44100 -t 10 -g 25 -c:v libx264 \
    -preset veryfast -pix_fmt yuv420p -c:a aac -movflags +faststart sample.mp4
"$ffmpeg" -y -hide_banner -loglevel error -i sample.mp4 -an -c copy -hls_time 1 -hls_list_size 0 -f hls image.m3u8
"$ffmpeg" -y -hide_banner -loglevel error -i sample.mp4 -vn -c copy -hls_time 1 -hls_list_size 0 -f hls sound.m3u8
cat > test.m3u8 <<'EOF'
#EXTM3U
#EXT-X-VERSION:3
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="sound",NAME="Track 1",DEFAULT=YES,AUTOSELECT=YES,URI="sound.m3u8"
#EXT-X-STREAM-INF:BANDWIDTH=2000000,RESOLUTION=640x360,CODECS="avc1.64001e,mp4a.40.2",AUDIO="sound"
image.m3u8
EOF
