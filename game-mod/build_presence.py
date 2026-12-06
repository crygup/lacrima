"""Build the optional presence HUD and its Discord portraits from an installed game."""
import argparse
import json
import re
import sys
import subprocess
import tempfile
from pathlib import Path
from xml.etree import ElementTree as ET
from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT.parent / "crygups-vindicta-crosshair"))
from build import compile_layout, resource, resource_blocks, write_vpk

def build(game, viewer, compiler, artwork):
    artwork.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as directory:
        work = Path(directory)
        def extract(paths, output, decode=True):
            subprocess.run([viewer, "-i", game / "pak01_dir.vpk", "-o", output,
                            *(["-d"] if decode else []), "-f", ",".join(paths)], check=True)
        layout = "panorama/layout/citadel_hud_top_bar"
        board = "panorama/layout/hideout/hideout_in_world_ranked"
        template = "panorama/scripts/async.vts_c"
        extract(["scripts/heroes.vdata_c", layout+".vxml_c", board+".vxml_c"], work)
        extract([layout+".vxml_c", board+".vxml_c", template], work/"raw", False)
        heroes = (work/"scripts/heroes.vdata").read_text(encoding="utf-8")
        entries = re.split(r"(?m)^\t(hero_\w+) =\s*\n", heroes)
        names_file = game / "resource/localization/citadel_gc_hero_names/citadel_gc_hero_names_english.txt"
        names = dict(re.findall(r'"(hero_\w+):n"\s+"([^"]+)"',names_file.read_text(encoding="utf-8-sig")))
        tokens = (game/"resource/localization/citadel_gc/citadel_gc_english.txt").read_text(encoding="utf-8-sig")
        phrases = dict(re.findall(r'"(Steam_Citadel_Hideout_\w+)"\s+"([^"]+)"',tokens))
        table, images = {}, {}
        for key, block in zip(entries[1::2],entries[2::2]):
            token = re.search(r'm_strHideoutRichPresence = "#(\w+)"',block)
            if not token or key not in names: continue
            skills = re.findall(r'(?m)^\s*ESlot_Signature_[1-4] = "(\w+)"', block)
            table[key] = [names[key], token[1], phrases[token[1]], skills]
            for field, suffix in [("m_strIconHeroCard",""),("m_strIconHeroCardCritical","-critical")]:
                path=re.search(field+r' = panorama:"file://\{images\}/([\w/]+)\.(\w+)"',block)
                if path: images[key+suffix]="panorama/images/"+path[1]+"_"+path[2]
        extract([v+".vtex_c" for v in dict.fromkeys(images.values())],work)
        for key,path in images.items():
            with Image.open(work/(path+".png")) as im:
                im.thumbnail((256,256))
                im.save(artwork/(key+".png"),optimize=True)
        for key in table:
            if key not in images: raise ValueError("Missing portrait for "+key)
            if key+"-critical" not in images:
                (artwork/(key+"-critical.png")).write_bytes((artwork/(key+".png")).read_bytes())
        (artwork/"deadlock.png").write_bytes((ROOT/"assets/deadlock-icon.png").read_bytes())
        manifest={"id":"crygup_discord_status","name":"crygup's discord status","fields":[
            {"key":k,"label":label,"choices":["Hidden","Shown"]} for k,label in [("rank","Current rank"),("kda","Match KDA")]]}
        manifest["fields"].append({"key":"hide_hideout_count","label":"Hide Hideout player count","choices":["Off","On"]})
        files={"deadlock_local/settings.json":json.dumps(manifest).encode()}
        for base,script in [(layout,"presence"),(board,"presence_rank")]:
            doc=ET.parse(work/(base+".xml")).getroot()
            scripts=doc.find("scripts")
            if scripts is None: scripts=ET.Element("scripts"); doc.insert(1,scripts)
            ref="panorama/scripts/crygup_"+script+".vts"
            for path in ["panorama/scripts/deadlock_local_config.vts",ref]:
                ET.SubElement(scripts,"include",{"src":"s2r://"+path})
            files[base+".vxml_c"]=compile_layout(compiler,doc,work/(script+".vxml_c"),(work/"raw"/(base+".vxml_c")).read_bytes())
            version,blocks=resource_blocks((work/"raw"/template).read_bytes())
            source=(ROOT/"game-mod"/(script+".js")).read_text(encoding="utf-8").replace("/* HERO_TABLE */ {}",json.dumps(table))
            if script == "presence":
                source += "\n" + (ROOT/"game-mod/party_invites.js").read_text(encoding="utf-8")
            blocks[b"DATA"]=source.encode()
            files[ref+"_c"]=resource(version,blocks)
        write_vpk(ROOT/"assets/discord-status.vpk",files)
        print(len(table),"heroes",len(images),"portraits")

if __name__=="__main__":
    parser=argparse.ArgumentParser()
    for arg in ("game","viewer","compiler","artwork"): parser.add_argument(arg,type=Path)
    build(**vars(parser.parse_args()))
