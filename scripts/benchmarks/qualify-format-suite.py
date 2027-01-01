#!/usr/bin/env python3
"""Independent receipt validator/runner for the exact PlyBridge benchmark-formats CLI.

Never ranks invalid/unavailable lanes. Synthetic fixture membership oracle is
independent of native driver queries; actual query result digests must also
agree. For real CC0 data, canonical full-read + independent application oracle
are the available evidence, not an independently generated membership fixture.
"""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import re
import shutil
import signal
import statistics
import subprocess
import time

FORMAT_CLI = {"pgn":"pgn","plybyte":"plybyte","si4":"scid4","cbh":"chess_base","2cbh":"chess_base2"}
ADMITTED = {"valid","scoped"}
STATUSES = ADMITTED | {"invalid","unavailable"}
OPS = (
    "Player (either colour, folded exact name)", "Year at or after given year",
    "Exact position (mainline)", "Queenless material (both sides, mainline)",
    "Player AND exact position", "Opening explorer (first mainline occurrence)",
)
FLOOR = 2 * 1024**3

def require(condition, message):
    if not condition:
        raise ValueError(message)

def sha(path):
    h=hashlib.sha256()
    with path.open("rb") as f:
        for block in iter(lambda:f.read(1024*1024),b""):
            h.update(block)
    return h.hexdigest()

def digest(value):
    return isinstance(value,str) and re.fullmatch("[0-9a-f]{64}",value) is not None

def number(x):
    return type(x) in (int,float) and math.isfinite(x) and x>=0

def close(a,b):
    return number(a) and number(b) and math.isclose(a,b,rel_tol=1e-12,abs_tol=1e-12)

def median_is(raw,actual,runs,context):
    require(isinstance(raw,list) and len(raw)==runs and all(number(x) for x in raw),context+": raw trials absent or invalid")
    require(close(statistics.median(raw),actual),context+": median not derived from raw trials")

def validated_report(report, *, source_sha, source_bytes, records, formats, runs, scratch_mib,
                     player, since_year, position_fen, page_size, membership_limit, helper_sha,
                     oracle=None):
    require(report["schema_version"]==1,"unknown format suite report schema")
    require(report["requested_records"]==records and report["selected_records"]==records,"selected record count differs from predeclared workload")
    require(report["source_sha256"]==source_sha and report["source_bytes"]==source_bytes,"source bytes/hash differ")
    require(report["source_unchanged"] is True,"app did not verify immutable source")
    require(report["scratch_cleaned"] is True and report["scratch_cleanup_warning"] is None,"app scratch cleanup incomplete")
    require(report["scratch_budget_bytes"]==scratch_mib*1024**2,"scratch cap differs")
    require(digest(report["canonical_sha256"]) and report["canonical_bytes"]>0 and report["canonical_digest_schema"],"missing canonical exact logical source proof")
    require(number(report["canonicalization_seconds"]),"invalid canonicalization time")
    config={"player":player,"since_year":since_year,"position_fen":position_fen,"page_size":page_size,"membership_limit":membership_limit,"runs":runs}
    require(all(report["query_config"].get(k)==v for k,v in config.items()),"query configuration not predeclared")
    lanes=report["lanes"]
    require([x["format"] for x in lanes]==[FORMAT_CLI[f] for f in formats],"lane count/order/format differs")
    if oracle is not None:
        require(oracle["records"]==records and oracle["source_sha256"]==source_sha and oracle["source_bytes"]==source_bytes,"synthetic oracle source identity mismatch")
        require((oracle["player"],oracle["since_year"],oracle["position_fen"])==(player,since_year,position_fen),"synthetic oracle query configuration mismatch")
    invalid=[]; read_results=[]; comparisons={op:[] for op in OPS}; all_lanes=[]
    for lane in lanes:
        label=lane["format"]
        require(lane["status"] in STATUSES and lane["read_status"] in STATUSES,label+": invalid status")
        if lane["status"]=="invalid" or lane["read_status"]=="invalid":
            invalid.append(label+": "+str(lane["reason"] or lane["read_reason"]))
        if lane["status"] not in ADMITTED:
            require(bool(lane["reason"]),label+": nonadmitted lane without reason")
            require(lane["read_median_seconds"] is None and lane["read_trials_seconds"]==[],label+": timings attached to nonadmitted lane")
        else:
            require(lane["logical_sha256"]==report["canonical_sha256"],label+": different admitted logical digest")
            require(type(lane["storage_bytes"]) is int and lane["storage_bytes"]>0,label+": missing actual persistent family bytes")
            if label in ("chess_base","chess_base2"):
                require(helper_sha and lane["builder_executable_sha256"]==helper_sha,label+": unverified independent writer binary")
            if label=="pgn":
                require(lane["build_seconds"] is None,"PGN baseline incorrectly classified as writer")
            else:
                require(number(lane["build_seconds"]),label+": missing actual build time")
        if lane["read_status"]=="valid":
            require(lane["status"] in ADMITTED,label+": read ranked despite nonadmitted lane")
            median_is(lane["read_trials_seconds"],lane["read_median_seconds"],runs,label+" read")
            require(lane["read_median_seconds"]>0,label+": zero read median")
            read_results.append({
                "format":label,"driver":lane["driver"],"build_driver":lane["build_driver"],
                "admission":lane["status"],"storage_bytes":lane["storage_bytes"],"storage_auxiliary_bytes":lane["storage_auxiliary_bytes"],
                "build_seconds_verified_end_to_end":lane["build_seconds"],"read_raw_seconds":lane["read_trials_seconds"],
                "read_median_seconds":lane["read_median_seconds"],"read_median_records_per_second":records/lane["read_median_seconds"],
                "target_coverage":lane["target_coverage"],"target_normalizations":lane["target_normalizations"],
                "scope":lane["reason"],"read_scope":lane["read_reason"]
            })
        else:
            require(lane["read_median_seconds"] is None and lane["read_trials_seconds"]==[],label+": unverified read timing")
        cases=lane["query_cases"]
        require([c["operation"] for c in cases]==list(OPS),label+": query case count/order missing")
        raw_report=lane["query_report"]
        raw=({c["operation"]:c for c in raw_report["cases"]} if raw_report is not None else {})
        if raw_report is not None:
            require(set(raw)==set(OPS) and len(raw_report["cases"])==len(OPS),label+": duplicate or missing raw query")
            require(all(raw_report["config"].get(k)==v for k,v in config.items()),label+": raw query changed config")
        for case in cases:
            op=case["operation"]; context=label+"/"+op
            require(case["status"] in STATUSES,context+": unknown status")
            if case["status"]=="invalid":
                invalid.append(context+": "+str(case["reason"]))
            count_time=case["median_count_or_statistics_seconds"]; page_time=case["median_first_page_seconds"]
            is_timed=count_time is not None or page_time is not None
            if is_timed:
                require(case["status"] in ADMITTED and lane["status"] in ADMITTED,context+": nonadmitted comparison has timings")
                require(number(count_time) and number(page_time) and digest(case["membership_sha256"]),context+": partial query timing/proof")
            else:
                require(count_time is None and page_time is None and bool(case["reason"]),context+": omitted timing without explanation")
            r=raw.get(op)
            if r is not None and r.get("full_membership_verified"):
                require(r["observed_count"]==r["expected_count"] and r["observed_membership_sha256"]==r["expected_membership_sha256"],context+": independent query oracle mismatch")
                if oracle is not None:
                    expected=oracle["cases"][op]
                    require(r["observed_count"]==expected["count"],context+": independent authored fixture count mismatch")
                    if expected["ordinal_membership_sha256"] is not None:
                        require(r["verified_sequence_membership_sha256"]==expected["ordinal_membership_sha256"],context+": independent authored fixture ordinal digest mismatch")
            if not is_timed:
                continue
            require(r is not None and r["status"] in ADMITTED and r["full_membership_verified"],context+": timed comparison without exact full raw verification")
            require(case["membership_sha256"]==r["verified_sequence_membership_sha256"],context+": comparative membership digest differs from raw proof")
            require(case["explorer_sha256"]==r["observed_explorer_sha256"]==r["expected_explorer_sha256"],context+": comparative explorer aggregate mismatch")
            if op==OPS[-1]:
                require(digest(case["explorer_sha256"]),context+": missing exact explorer aggregate")
            trials=r["trials"]
            median_is([t["count_or_statistics_seconds"] for t in trials],count_time,runs,context+" count/statistics")
            median_is([t["first_page_seconds"] for t in trials],page_time,runs,context+" first page")
            require(close(r["median_count_or_statistics_seconds"],count_time) and close(r["median_first_page_seconds"],page_time),context+": comparative timing differs from raw verified result")
            comparisons[op].append({"format":label,"status":case["status"],"reason":case["reason"],
                "count":r["observed_count"],"membership_sha256":case["membership_sha256"],
                "explorer_sha256":case["explorer_sha256"],"count_or_statistics_raw_seconds":[t["count_or_statistics_seconds"] for t in trials],
                "first_page_raw_seconds":[t["first_page_seconds"] for t in trials],
                "count_or_statistics_median_seconds":count_time,"first_page_median_seconds":page_time})
        all_lanes.append({"format":label,"admission":lane["status"],"reason":lane["reason"],"read_status":lane["read_status"],"read_reason":lane["read_reason"],
            "query_statuses":[{"operation":c["operation"],"status":c["status"],"reason":c["reason"],"timed":c["median_count_or_statistics_seconds"] is not None} for c in cases],
            "query_preparation":None if raw_report is None else {k:raw_report.get(k) for k in ("preparation_seconds","preparation","oracle_seconds","disposable_index_bytes","disposable_peak_scratch_bytes")}})
    for op, group in comparisons.items():
        if group:
            require(len(group)>=2,op+": comparison timing with only one lane")
            require(len({(r["count"],r["membership_sha256"],r["explorer_sha256"]) for r in group})==1,op+": timed lanes not equal")
    return {"source_sha256":source_sha,"source_bytes":source_bytes,"records":records,
            "canonical_sha256":report["canonical_sha256"],"canonical_digest_schema":report["canonical_digest_schema"],
            "canonicalization_seconds":report["canonicalization_seconds"],"scope":report["methodology"],
            "valid_equal_read_lanes":read_results,"independent_unranked_query_comparisons":comparisons,
            "all_lane_statuses":all_lanes,"invalid":invalid,"qualification":"pass" if not invalid and len(read_results)>=2 else "hold",
            "limitations":"No global speed ranking; query trials independently warmed, not paired. No claim beyond selected corpus. Optional unavailable lanes remain disclosed. Read trials include verified full logical digest; native format preparation and index costs reported separately."}

def run(args):
    exe=args.binary.resolve(strict=True); helper=args.brett_helper.resolve(strict=True) if args.brett_helper else None
    source=args.source.resolve(strict=True); scratch_parent=args.scratch_dir.resolve(strict=True)
    require(source.is_file() and exe.is_file() and not args.source.is_symlink(),"invalid source/binary")
    require(args.output.exists() is False,"output already exists")
    require(args.scratch_mib>0 and shutil.disk_usage(scratch_parent).free >= FLOOR + args.scratch_mib*1024**2,"insufficient disk headroom for declared scratch budget plus 2 GiB floor")
    formats=args.formats.split(",")
    require(len(formats)==len(set(formats)) and all(f in FORMAT_CLI for f in formats),"invalid formats")
    source_hash=sha(source); source_bytes=source.stat().st_size; helper_sha=sha(helper) if helper else None
    oracle=json.loads(args.oracle.read_text(encoding="utf-8")) if args.oracle else None
    args.output.mkdir(parents=False)
    out=args.output.resolve()
    scratch=scratch_parent/("plybridge-verified-run-"+out.name)
    require(not scratch.exists(),"owned scratch already exists")
    scratch.mkdir()
    receipt=out/"suite-receipt.json"
    cmd=[str(exe),"--json","benchmark-formats",str(source),"--formats",args.formats,"--records",str(args.records),"--runs",str(args.runs),"--scratch-dir",str(scratch),"--scratch-mib",str(args.scratch_mib),"--player",args.player,"--since-year",str(args.since_year),"--position-fen",args.position_fen,"--page-size",str(args.page_size),"--membership-limit",str(args.membership_limit),"--receipt",str(receipt)]
    if helper: cmd+=["--brett-helper",str(helper)]
    provenance={"binary_sha256":sha(exe),"helper_sha256":helper_sha,"source_sha256_before":source_hash,"source_bytes_before":source_bytes,
                "records":args.records,"formats":formats,"runs":args.runs,"scratch_mib":args.scratch_mib}
    (out/"launch.json").write_text(json.dumps(provenance,indent=2)+"\n",encoding="utf-8")
    start=time.monotonic(); guard=None
    with (out/"stdout.json").open("xb") as stdout,(out/"stderr.log").open("xb") as stderr:
        process=subprocess.Popen(cmd,stdout=stdout,stderr=stderr,start_new_session=True)
        while process.poll() is None:
            if shutil.disk_usage(scratch_parent).free<FLOOR: guard="2 GiB disk floor"
            elif time.monotonic()-start>args.timeout: guard="time budget"
            elif stdout.tell()>16*1024**2 or stderr.tell()>32*1024**2: guard="receipt/log size"
            if guard:
                os.killpg(process.pid,signal.SIGTERM)
                try:process.wait(timeout=15)
                except subprocess.TimeoutExpired:
                    os.killpg(process.pid,signal.SIGKILL); process.wait()
                break
            time.sleep(1)
        rc=process.wait()
    provenance.update({"exit":rc,"wall_seconds":time.monotonic()-start,"source_sha256_after":sha(source),
                       "source_bytes_after":source.stat().st_size,"scratch_empty":not any(scratch.iterdir()),"guard":guard})
    (out/"launch.json").write_text(json.dumps(provenance,indent=2)+"\n",encoding="utf-8")
    require(not guard,"run stopped by "+str(guard))
    require(provenance["source_sha256_after"]==source_hash and provenance["source_bytes_after"]==source_bytes,"external source immutability check failed")
    require(provenance["scratch_empty"],"external scratch cleanup check failed; leftover preserved")
    scratch.rmdir()
    require(rc in (0,2),"unexpected CLI failure; preserve raw stdout/stderr")
    report=json.loads(receipt.read_text(encoding="utf-8")); stdout_report=json.loads((out/"stdout.json").read_text(encoding="utf-8"))
    require(report==stdout_report,"receipt differs from actual stdout")
    summary=validated_report(report,source_sha=source_hash,source_bytes=source_bytes,records=args.records,formats=formats,runs=args.runs,scratch_mib=args.scratch_mib,
                       player=args.player,since_year=args.since_year,position_fen=args.position_fen,page_size=args.page_size,membership_limit=args.membership_limit,helper_sha=helper_sha,oracle=oracle)
    require((rc==0)==(summary["qualification"]=="pass"),"CLI exit disposition differs from validated report")
    (out/"validated-summary.json").write_text(json.dumps(summary,indent=2)+"\n",encoding="utf-8")
    print(json.dumps({"qualification":summary["qualification"],"valid_equal_read_lanes":len(summary["valid_equal_read_lanes"]),"invalid":summary["invalid"],"source_sha256":source_hash,"canonical_sha256":summary["canonical_sha256"]},indent=2))
    return rc

if __name__=="__main__":
    p=argparse.ArgumentParser(); p.add_argument("--binary",required=True,type=Path)
    p.add_argument("--source",required=True,type=Path);p.add_argument("--oracle",type=Path)
    p.add_argument("--output",required=True,type=Path);p.add_argument("--scratch-dir",required=True,type=Path)
    p.add_argument("--brett-helper",type=Path);p.add_argument("--formats",default="pgn,plybyte,si4,cbh,2cbh")
    p.add_argument("--records",type=int,default=100000);p.add_argument("--runs",type=int,default=3)
    p.add_argument("--scratch-mib",type=int,default=1024);p.add_argument("--player",default="Player000")
    p.add_argument("--since-year",type=int,default=2000);p.add_argument("--position-fen",default="rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1")
    p.add_argument("--page-size",type=int,default=50);p.add_argument("--membership-limit",type=int,default=100000);p.add_argument("--timeout",type=int,default=1800)
    args=p.parse_args()
    try: raise SystemExit(run(args))
    except (ValueError,KeyError,OSError,TypeError) as exc:
        print("qualification HOLD:",exc,file=__import__("sys").stderr);raise SystemExit(2)
