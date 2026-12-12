"""Original HAM8 command grid, MIT OR Apache-2.0, Codex-assisted.

ILBM file control planes are high (LightWave ILBM CAMG documentation).
AGA modifications retain two low bits (Commodore AA specification, p. 4).
Expected colors are tabulated here, not produced by a decoder.
"""
import hashlib
import json
import struct
from pathlib import Path

ROOT = Path(__file__).resolve().parent
PALETTE = [(i * 3 + 1, i * 2 + 2, 255 - i * 4) for i in range(64)]
PALETTE[0] = (23, 66, 109)
TAIL = [63, 0x7F, 0x80, 0xFF, 1, 0x40, 0xBF, 0xC0, 2, 0x55, 0xAA, 0xD5, 62, 0xFF]
TAIL_RGB = [(190,128,3),(190,128,255),(2,128,255),(2,252,255),
            (4,4,251),(4,4,3),(252,4,3),(252,0,3),(7,6,247),
            (7,6,87),(171,6,87),(171,86,87),(187,126,7),(187,254,7)]
COMMANDS = [[0x41,0x82,0xC3]+TAIL, [0xAC,0x5A,0xD5]+TAIL,
            [0xFE,0x81,0x42]+TAIL] + [list(range(i,i+16))+[0x7F] for i in range(0,64,16)]
EXPECTED = [[(23,66,5),(11,66,5),(11,14,5)]+TAIL_RGB,
            [(179,66,109),(179,66,105),(179,86,105)]+TAIL_RGB,
            [(23,250,109),(7,250,109),(7,250,9)]+TAIL_RGB]
for start in range(0,64,16):
    row = PALETTE[start:start+16]
    EXPECTED.append(row + [(row[-1][0],row[-1][1],255)])

def chunk(tag, data):
    return tag + struct.pack('>I',len(data)) + data + bytes(len(data)%2)

def pack(row):
    result = bytearray([128])
    p = 0
    while p < len(row):
        end = p + 1
        while end < min(p+128,len(row)) and row[end] == row[p]:
            end += 1
        count = end-p
        result.extend((257-count,row[p]) if count > 1 else (0,row[p]))
        p = end
    return result

def make(compression=0, masking=0):
    width,height = 17,7
    header = struct.pack('>HHhhBBBBHBBhh',width,height,0,0,8,masking,compression,0,0x82,1,1,width,height)
    body, expected = bytearray(),bytearray()
    for codes,colors in zip(COMMANDS,EXPECTED):
        opaque = [x%4 != 1 for x in range(width)]
        for plane in range(8+(masking==1)):
            row = bytearray([255]*4)
            for x,code in enumerate(codes):
                bit = opaque[x] if plane == 8 else (code>>plane)&1
                if not bit:
                    row[x//8] &= ~(128>>(x%8))
            body.extend(pack(row) if compression else row)
        for x,color in enumerate(colors):
            expected.extend(color)
            if masking:
                expected.append(255 if (opaque[x] if masking==1 else codes[x]!=0x82) else 0)
    data = b'ILBM'+chunk(b'BMHD',header)+chunk(b'CMAP',bytes(v for c in PALETTE for v in c))
    data += chunk(b'CAMG',struct.pack('>I',0x800))+chunk(b'BODY',body)
    return b'FORM'+struct.pack('>I',len(data))+data,bytes(expected)

def main():
    manifest = {'author':'PhotoCraft HAM8 contribution (OpenAI Codex-assisted)',
                'license':'MIT OR Apache-2.0','origin':'Original synthetic command/color grid',
                'generator':'generate.py','palette_rgb8':PALETTE,'command_rows':COMMANDS,
                'expected_rgb8_rows':EXPECTED,'files':[]}
    for name,options in {'ham8-stored':{},'ham8-byterun1':{'compression':1},
                         'ham8-mask':{'compression':1,'masking':1},'ham8-transparent':{'masking':2}}.items():
        data,expected = make(**options)
        suffix = '.rgba' if options.get('masking') else '.rgb'
        (ROOT/(name+'.iff')).write_bytes(data)
        (ROOT/(name+suffix)).write_bytes(expected)
        manifest['files'].append({'file':name+'.iff','sha256':hashlib.sha256(data).hexdigest(),
            'width':17,'height':7,'options':options,'expected':name+suffix,
            'expected_sha256':hashlib.sha256(expected).hexdigest()})
    (ROOT/'manifest.json').write_text(json.dumps(manifest,indent=2)+'\n',encoding='utf-8')

if __name__ == '__main__':
    main()
