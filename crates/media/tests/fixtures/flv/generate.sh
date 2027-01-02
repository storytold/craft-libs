#!/bin/sh
# The checked-in copy was created with FFmpeg 8.0.1-3ubuntu2 (with libx264).
output=${1:-"$(dirname "$0")/avc_aac.flv"}
video="nullsrc=size=64x48:rate=10,geq=lum='if(between(X,4+6*N,19+6*N)*between(Y,12,35),200,24)':cb=96:cr=160"
audio="sine=frequency=523.25:sample_rate=24000"

exec ffmpeg -v error -y -nostdin \
  -f lavfi -i "$video" -f lavfi -i "$audio" -t 0.5 \
  -map_metadata -1 -c:v libx264 -threads:v 1 -pix_fmt yuv420p \
  -g 12 -bf 1 -x264-params b-adapt=0 -bsf:v filter_units=remove_types=6 \
  -c:a aac -b:a 32k -flags:a +bitexact -fflags +bitexact -f flv "$output"
