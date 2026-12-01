#!/usr/bin/env python3
"""Local synthetic/public-fixture functional smoke, not a measured FAR/FRR/CER study."""
import argparse, array, json, math, os, pathlib, platform, random, resource, subprocess, sys, tempfile, time, wave

RATE = 16000

def read(path):
    with wave.open(str(path), "rb") as f:
        assert (f.getnchannels(), f.getsampwidth(), f.getframerate()) == (1, 2, RATE), path
        data = array.array("h")
        data.frombytes(f.readframes(f.getnframes()))
        if sys.byteorder != "little":
            data.byteswap()
        return list(data)

def write(path, samples):
    data = array.array("h", (max(-32768, min(32767, round(s))) for s in samples))
    if sys.byteorder != "little":
        data.byteswap()
    with wave.open(str(path), "wb") as f:
        f.setparams((1, 2, RATE, 0, "NONE", "not compressed"))
        f.writeframes(data.tobytes())

def pcm(samples):
    data = array.array("h", samples)
    if sys.byteorder != "little":
        data.byteswap()
    return data.tobytes()

def run(bin, args, data=None):
    before = resource.getrusage(resource.RUSAGE_CHILDREN)
    begin = time.monotonic()
    result = subprocess.run([str(bin), *map(str,args)], input=data, capture_output=True, timeout=120)
    wall = time.monotonic() - begin
    after = resource.getrusage(resource.RUSAGE_CHILDREN)
    ms_cpu = (after.ru_utime + after.ru_stime - before.ru_utime - before.ru_stime)*1000
    # Cumulative maximum across children of this benchmark process, not per-case RSS.
    peak_kib = after.ru_maxrss // (1024 if sys.platform=="darwin" else 1)
    return result, {"wall_ms":round(wall*1000), "cpu_ms":round(ms_cpu),
        "mean_cpu_pct_one_core":round(ms_cpu/(wall*10),1), "max_child_rss_so_far_kib":peak_kib}

def mix(a,b,ga,gb):
    n = max(len(a), len(b))
    return [(a[i] if i < len(a) else 0)*ga +(b[i] if i < len(b) else 0)*gb for i in range(n)]

def main():
    cli=argparse.ArgumentParser()
    cli.add_argument("--bin",type=pathlib.Path,required=True)
    cli.add_argument("--models",type=pathlib.Path,required=True)
    cli.add_argument("--fixtures",type=pathlib.Path,required=True)
    cli.add_argument("--threshold",type=float,default=.5)
    opt=cli.parse_args()
    b=opt.bin.resolve()
    m=opt.models.resolve()
    female=read(opt.fixtures/"zh-voice-sample-f.wav")
    male=read(opt.fixtures/"zh-voice-sample-m.wav")
    both=read(opt.fixtures/"zh-combined.wav")
    rng=random.Random(4)
    weak=[s*.12+rng.uniform(-130,130) for s in female]
    cases=[
        ("target_same_as_enrollment",female),
        ("non_target_only",male),
        ("two_talkers_equal_gain",mix(female,male,.55,.55)),
        ("two_talkers_interferer_plus_12_db_gain",mix(female,male,.23,.92)),
        ("target_weaker_plus_generated_noise",weak),
        ("target_short_0p8s",female[8000:20800]),
        ("target_too_short_0p2s",female[:3200]),
        ("public_chinese_mixture",both),
        ("synthetic_24s_loop",((female+[0]*5000)*8)[:24*RATE]),
        ("silence",[0]*(2*RATE)),
    ]
    ret=[]
    with tempfile.TemporaryDirectory(prefix="openless-speaker-smoke-") as temp:
        tmp=pathlib.Path(temp)
        profile=tmp/"profile.wav"
        enroll_pcm=pcm((female*5)[:RATE*15])
        r, _=run(b,["enroll-memory",profile],enroll_pcm)
        assert r.returncode==0 and not r.stdout,r.stderr.decode(errors="replace")
        for label,audio in cases:
            src=tmp/"input.wav"
            dst=tmp/"out.wav"
            dst.unlink(missing_ok=True)
            write(src,audio)
            r, perf=run(b,["process",m,profile,src,dst,opt.threshold])
            assert (dst.exists()) == (r.returncode==0)
            item={"test":label,"exit":r.returncode,**perf}
            if r.stdout: item["pipeline"]=json.loads(r.stdout)
            if r.returncode not in (0,3): item["error"]=r.stderr.decode(errors="replace").strip()
            ret.append(item)

        framed=profile.read_bytes()
        broken = tmp/"broken-models"
        broken.mkdir()
        (broken/"enroll.onnx").write_bytes(b"corrupt")

        types=[
            ("pipe_target",m,framed,pcm(female),opt.threshold,0,True),
            ("pipe_non_target",m,framed,pcm(male),opt.threshold,3,False),
            ("pipe_corrupt_model",broken,framed,pcm(female),opt.threshold,2,False),
            ("pipe_malformed_profile",m,b"x"*44,pcm(female),opt.threshold,2,False),
            ("pipe_missing_models",tmp/"none",framed,pcm(female),opt.threshold,2,False),
            ("pipe_truncated_input",m,framed,b"\x01",opt.threshold,2,False),
            ("pipe_invalid_threshold",m,framed,pcm(female),"NaN",2,False),
        ]
        for label,models,ref,samples,t,expected,has_audio in types:
            r, perf=run(b,["process-memory",models,t],len(ref).to_bytes(4,"little")+ref+samples)
            assert r.returncode==expected, (label,r.returncode,r.stderr)
            assert bool(r.stdout)==has_audio and len(r.stdout)%2==0
            if has_audio: assert r.stdout != samples, "unchanged input is not accepted output"
            ret.append({"test":label,"exit":r.returncode,"pcm_out_bytes":len(r.stdout),**perf})
    print(json.dumps({"platform":platform.platform(),"threshold":opt.threshold,"cases":ret},indent=2,ensure_ascii=False))
if __name__=="__main__":
    main()
