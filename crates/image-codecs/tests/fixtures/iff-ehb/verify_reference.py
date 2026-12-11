"""Compare original fixtures to an external FFmpeg process, without linking it.

Usage: python verify_reference.py /path/to/ffmpeg
Prints a reproducible receipt; does not read FFmpeg source or write image files.
MIT OR Apache-2.0.
"""
import hashlib
import json
import subprocess
import sys
from pathlib import Path

root = Path(__file__).resolve().parent
ffmpeg = sys.argv[1]
version = subprocess.check_output([ffmpeg, '-version'], text=True).splitlines()[0]
results = []
for item in json.loads((root / 'manifest.json').read_text(encoding='utf-8'))['files']:
    expected = (root / item['expected']).read_bytes()
    alpha = item['expected'].endswith('.rgba')
    raw = subprocess.check_output([ffmpeg, '-v', 'error', '-i', str(root / item['file']),
                                   '-frames:v', '1', '-f', 'rawvideo',
                                   '-pix_fmt', 'rgba' if alpha else 'rgb24', '-'])
    match = raw == expected
    results.append({'file': item['file'], 'bytes': len(raw), 'exact_match': match,
                    'reference_sha256': hashlib.sha256(raw).hexdigest()})
print(json.dumps({'reference': version, 'results': results}, indent=2))
sys.exit(0 if all(r['exact_match'] for r in results) else 1)
