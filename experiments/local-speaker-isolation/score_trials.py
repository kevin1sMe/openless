#!/usr/bin/env python3
"""Summarize locally labeled whole-utterance dictation trials, without uploading them."""
import argparse, collections, json, unicodedata

def normalized(s):
    return [c for c in unicodedata.normalize("NFKC", s).casefold()
            if not c.isspace() and not unicodedata.category(c).startswith("P")]

def distance(a,b):
    row=list(range(len(b)+1))
    for i,x in enumerate(a,1):
        next_row=[i]
        for j,y in enumerate(b,1):
            next_row.append(min(row[j]+1,next_row[j-1]+1,row[j-1]+(x!=y)))
        row=next_row
    return row[-1]

def rate(n,d): return {"events":n,"trials_or_chars":d,"ratio":n/d if d else None}

def summarize(rows):
    filtered=[r for r in rows if r["mode"]=="gate"]
    non=[r for r in filtered if not r["target_present"]]
    pos=[r for r in filtered if r["target_present"]]
    out={}
    # Whole-utterance pass/reject; overlap leakage is annotated separately.
    out["false_accept"]=rate(sum(r["accepted"] for r in non),len(non))
    out["false_reject"]=rate(sum(not r["accepted"] for r in pos),len(pos))
    overlap=[r for r in pos if isinstance(r.get("background_text_leaked"),bool)]
    out["annotated_overlap_leak"]=rate(sum(r["background_text_leaked"] for r in overlap),len(overlap))
    for mode in ["baseline","gate"]:
        values=[(normalized(r["reference"]),normalized(r["transcript"])) for r in rows
                if r["mode"]==mode and r["target_present"]]
        out[mode+"_cer"]=rate(sum(distance(a,b) for a,b in values),sum(len(a) for a,_ in values))
    values=sorted(r["extra_ms"] for r in filtered if r.get("extra_ms") is not None)
    out["extra_ms"]={"n":len(values),"p50":values[(len(values)-1)//2] if values else None,
        "p95":values[max(0, (len(values)*95+99)//100-1)] if values else None}
    return out

def main():
    p=argparse.ArgumentParser();p.add_argument("jsonl")
    with open(p.parse_args().jsonl,encoding="utf-8") as f:
        rows=[json.loads(line) for line in f if line.strip()]
    for r in rows:
        assert r["mode"] in ("gate","baseline")
        assert isinstance(r["target_present"],bool) and isinstance(r["accepted"],bool)
        assert r["accepted"] or not r["transcript"]
    groups=collections.defaultdict(list)
    for r in rows: groups[r.get("condition","unspecified")].append(r)
    print(json.dumps({"overall":summarize(rows),"conditions":{k:summarize(v) for k,v in groups.items()}},
        indent=2,ensure_ascii=False))

if __name__=="__main__": main()
