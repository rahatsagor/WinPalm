#!/bin/bash
# Rebuild the GitHub previews from the 101-second WinPalm 1.2 master.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd -P)"
if [[ $# -lt 1 || $# -gt 2 || ! -f "$1" ]]; then
  echo "usage: $0 <launch film.mp4> [verified screenshot directory]" >&2
  exit 1
fi
for tool in ffmpeg img2webp webpmux python3; do
  command -v "$tool" >/dev/null || { echo "error: $tool not found" >&2; exit 1; }
done
SRC=$1
CAPTURES=${2:-"$ROOT/../winpalm-dev/website/public/media/guides/ui-b5c21d1"}
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$WORK/out" "$WORK/hero"
# Avoid a stale or partial set if a source is missing or the render fails.
python3 - "$CAPTURES" "$WORK/out" <<'PY'
import hashlib,json,pathlib,shutil,sys
src,out=map(pathlib.Path,sys.argv[1:])
m=json.loads((src/'manifest.json').read_text())
for stem in ('fullscreen','display-pinned','settings-display','trackpad','simple','starters','app-actions'):
    name=stem+'.webp'
    if hashlib.sha256((src/name).read_bytes()).hexdigest()!=m['outputs'][name]:
        raise ValueError('Screenshot hash mismatch: '+name)
    shutil.copyfile(src/name,out/('ui-'+name))
PY
encode() {
  # Full frames preserve flat UI panels and fine text during playback.
  img2webp -loop 0 -kmin 0 -kmax 1 -sharp_yuv -lossy -q 65 -m 4 -exact -d 83 "$WORK/$1"/f*.png -o "$WORK/out/$1.webp" >"$WORK/$1.log" 2>&1 || { cat "$WORK/$1.log" >&2; return 1; }
  webpmux -info "$WORK/out/$1.webp" > "$WORK/$1.info"
  grep -q 'Loop Count : 0' "$WORK/$1.info"
  echo "$1.webp: $(wc -c < "$WORK/out/$1.webp") bytes"
}
# Cut on the animation beats. Open with touch and pinning, then show
# pointer location, Deck switching, a window move and direct dictation.
export HERO_CUTS="32.5 3.2
36.5 3.1
20.6 3
50.5 3.1
54.5 2.2
60.5 4.9"
inputs=()
streams=""
count=0
while read -r start length; do
  inputs+=(-ss "$start" -t "$length" -i "$SRC")
  streams+="[$count:v]"
  count=$((count+1))
done <<< "$HERO_CUTS"
ffmpeg -nostdin -v error -y "${inputs[@]}" \
  -filter_complex "${streams}concat=n=$count:v=1:a=0,fps=12,scale=800:-2:flags=lanczos[v]" \
  -map '[v]' -threads 2 "$WORK/hero/f%04d.png"
encode hero

export CHAPTERS="display 32.4 7.2
trackpad 14.4 9.2
keyboard 24.4 7.2
custom 40.4 5.1
deck 46.4 7.2
apps-media 54.4 5.2
voice 60.4 5.2"
while read -r name start duration; do
  mkdir -p "$WORK/$name"
  width=480
  if [[ "$name" == display ]]; then width=800; fi
  ffmpeg -nostdin -v error -y -ss "$start" -t "$duration" -i "$SRC" \
    -vf "fps=12,scale=$width:-2:flags=lanczos" -threads 2 "$WORK/$name/f%04d.png"
  encode "$name"
done <<< "$CHAPTERS"
ffmpeg -nostdin -v error -y -ss 34.1 -i "$SRC" \
  -frames:v 1 -vf 'scale=1280:-2:flags=lanczos' -q:v 2 "$WORK/out/film.jpg"

python3 - "$SRC" "$WORK/out" "$CAPTURES" <<'PY'
import hashlib,json,os,pathlib,sys
source,out,captures=map(pathlib.Path,sys.argv[1:])
digest=lambda path:hashlib.sha256(path.read_bytes()).hexdigest()
shots=json.loads((captures/'manifest.json').read_text())
cuts=[[float(v) for v in line.split()] for line in os.environ['HERO_CUTS'].splitlines()]
chapters={name:[float(start),float(length)] for name,start,length in
          (line.split() for line in os.environ['CHAPTERS'].splitlines())}
for name,seconds in [('hero',sum(c[1] for c in cuts)),*((k,v[1]) for k,v in chapters.items())]:
    info=(out.parent/(name+'.info')).read_text()
    # WebP can merge identical frames. Check elapsed playback time instead.
    durations=[int(row.split()[6]) for row in info.splitlines() if row.strip().split(':')[0].isdigit()]
    elapsed=sum(durations)/1000
    if len(durations)<2 or abs(elapsed-seconds)>0.18:
        raise ValueError(f'Unexpected playback duration for {name}: {elapsed}s')
    print(f'{name}: {len(durations)} frames, {elapsed:.3f}s')
record={'sourceFile':source.name,'sourceSha256':digest(source),'posterSeconds':34.1,
        'appCommit':shots['appCommit'],'screenshotSource':shots['source'],
        'heroCuts':cuts,'chapters':chapters,'fullCanvasKeyframes':True,
        'outputs':{p.name:digest(p) for p in sorted(out.iterdir())}}
(out/'manifest.json').write_text(json.dumps(record,indent=2)+'\n')
PY
mkdir -p "$ROOT/docs/media"
cp "$WORK/out/"* "$ROOT/docs/media/"
