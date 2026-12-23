from pathlib import Path as _Path
_repo = _Path(__file__).resolve().parents[5]
import os as _os
_tools = _Path(_os.environ.get('WEIRDO_REPLAY_TOOLS', _repo.parent / '.tools'))

from pathlib import Path
import sys,csv,re,json
sys.path.insert(0,str(_tools) + '/AGaMEMnon')
from agamemnon.engine import lzw_codec
from agamemnon.engine.tx_decode import decode_tx
root=_tools / 'agm/work';out=Path('/tmp/ag32-clock-parity')
rows=list(csv.DictReader(Path('crates/weird-agrv2k/data/chipdb/pips_full.csv').open()))
results=[]
for i in range(5):
 d=root/f'parity_clock_buffer{i}';binary=(d/'top.bin').read_bytes();raw=binary[:8]+bytes(lzw_codec.decode(binary[8:]))[:99936]
 assert len(raw)==99944
 (out/f'buffer{i}-raw.bin').write_bytes(raw)
 route=decode_tx(str(d/'alta_db/route.tx')).decode();(out/f'buffer{i}-route.txt').write_text(route)
 assert f'ClkdisTILE(13,0):BufMUX{i:02}' in route
 tile=re.findall(r'LogicTILE\((\d+),(\d+)\):TileClkMUX00',route[:route.index(' net : #8')])[0]
 x,y=tile
 sels=[r for r in rows if r['x']==x and r['y']==y and r['mux']=='CFG_SEAMMUX' and int(r['sel'])<6]
 assert len(sels)==6
 active=[int(r['sel'])for r in sels if raw[8+int(r['byte'])]&int(r['mask'])]
 print(i,tile,active)
 assert active==[i],active
 results.append({'buffer':i,'tile':[int(x),int(y)],'active_selectors':active})
(out/'selectors.json').write_text(json.dumps(results,indent=2)+'\n')
