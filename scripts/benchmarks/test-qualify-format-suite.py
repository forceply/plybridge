#!/usr/bin/env python3
import copy
import importlib.util
import json
from pathlib import Path
import unittest

spec=importlib.util.spec_from_file_location("qualify",Path(__file__).with_name("qualify-format-suite.py"))
q=importlib.util.module_from_spec(spec); spec.loader.exec_module(q)
oracle=json.loads(Path(__file__).with_name("authored-smoke-12").joinpath("oracle.json").read_text(encoding="utf-8"))
A="a"*64; B="b"*64; C="c"*64
KW=dict(source_sha=oracle["source_sha256"],source_bytes=oracle["source_bytes"],records=12,
        formats=["pgn","plybyte"],runs=3,scratch_mib=512,player=oracle["player"],since_year=oracle["since_year"],
        position_fen=oracle["position_fen"],page_size=50,membership_limit=100000,helper_sha=None,oracle=oracle)
CONFIG={k:KW[k] for k in ("player","since_year","position_fen","page_size","membership_limit","runs")}

def fixture():
    raw=[];cases=[]
    for op in q.OPS:
        is_explorer=op==q.OPS[-1]
        member=oracle["cases"][op]["ordinal_membership_sha256"] or B
        agg=C if is_explorer else None
        trials=[{"count_or_statistics_seconds":0.01,"first_page_seconds":0.02},{"count_or_statistics_seconds":0.02,"first_page_seconds":0.03},{"count_or_statistics_seconds":0.03,"first_page_seconds":0.04}]
        raw.append({"operation":op,"status":"valid","full_membership_verified":True,
                    "observed_count":oracle["cases"][op]["count"],"expected_count":oracle["cases"][op]["count"],
                    "observed_membership_sha256":B,"expected_membership_sha256":B,
                    "verified_sequence_membership_sha256":member,"expected_explorer_sha256":agg,"observed_explorer_sha256":agg,
                    "trials":trials,"median_count_or_statistics_seconds":0.02,"median_first_page_seconds":0.03})
        cases.append({"operation":op,"status":"valid","reason":"same strict scope","membership_sha256":member,
                      "explorer_sha256":agg,"median_count_or_statistics_seconds":0.02,"median_first_page_seconds":0.03})
    lanes=[]
    for f in ("pgn","plybyte"):
        lanes.append({"format":f,"driver":"synthetic test","build_driver":"synthetic test","builder_executable_sha256":None,
                      "status":"valid","reason":"strict","storage_bytes":20,"storage_auxiliary_bytes":0,
                      "build_seconds":None if f=="pgn" else .1,"logical_sha256":A,"target_coverage":{},"target_normalizations":{},
                      "read_trials_seconds":[.1,.2,.3],"read_median_seconds":.2,"read_status":"valid","read_reason":"exact",
                      "query_report":{"config":CONFIG,"cases":copy.deepcopy(raw)},"query_cases":copy.deepcopy(cases)})
    return {"schema_version":1,"requested_records":12,"selected_records":12,"source_exhausted":False,
            "source_sha256":KW["source_sha"],"source_bytes":KW["source_bytes"],"source_unchanged":True,
            "scratch_cleaned":True,"scratch_cleanup_warning":None,"scratch_budget_bytes":512*1024**2,
            "canonical_sha256":A,"canonical_bytes":42,"canonical_digest_schema":"test","canonicalization_seconds":.1,
            "query_config":CONFIG,"methodology":"synthetic mock only", "lanes":lanes}

class Validation(unittest.TestCase):
    def test_all_valid_and_exact_oracle(self):
        x=q.validated_report(fixture(),**KW)
        self.assertEqual(x["qualification"],"pass")
        self.assertEqual(len(x["valid_equal_read_lanes"]),2)
        self.assertEqual(len(x["independent_unranked_query_comparisons"][q.OPS[-1]]),2)
    def test_source_changed(self):
        x=fixture();x["source_unchanged"]=False
        with self.assertRaisesRegex(ValueError,"immutable"):q.validated_report(x,**KW)
    def test_scratch_not_cleaned(self):
        x=fixture();x["scratch_cleaned"]=False
        with self.assertRaisesRegex(ValueError,"cleanup"):q.validated_report(x,**KW)
    def test_read_wrong_digest(self):
        x=fixture();x["lanes"][1]["logical_sha256"]=C
        with self.assertRaisesRegex(ValueError,"logical digest"):q.validated_report(x,**KW)
    def test_wrong_ordinal_digest_despite_internal_matching_oracle(self):
        x=fixture();x["lanes"][1]["query_report"]["cases"][0]["verified_sequence_membership_sha256"]=B
        with self.assertRaisesRegex(ValueError,"authored fixture ordinal digest"):q.validated_report(x,**KW)
    def test_wrong_expected_count_despite_internal_matching_oracle(self):
        x=fixture();r=x["lanes"][1]["query_report"]["cases"][0];r["observed_count"]=r["expected_count"]=99
        with self.assertRaisesRegex(ValueError,"authored fixture count"):q.validated_report(x,**KW)
    def test_fake_median(self):
        x=fixture();x["lanes"][1]["read_median_seconds"]=.01
        with self.assertRaisesRegex(ValueError,"median"):q.validated_report(x,**KW)
    def test_invalid_query_not_timed(self):
        x=fixture();c=x["lanes"][1]["query_cases"][0];c["status"]="invalid"
        with self.assertRaisesRegex(ValueError,"nonadmitted comparison"):q.validated_report(x,**KW)
    def test_scoped_no_comparison_valid(self):
        x=fixture()
        for lane in x["lanes"]:
            c=lane["query_cases"][-1];c["status"]="scoped";c["reason"]="incompatible aggregate";c["median_count_or_statistics_seconds"]=None;c["median_first_page_seconds"]=None
        summary=q.validated_report(x,**KW)
        self.assertEqual(summary["qualification"],"pass");self.assertEqual(summary["independent_unranked_query_comparisons"][q.OPS[-1]],[])
    def test_unavailable_lane_no_timing(self):
        x=fixture();lane=x["lanes"][1];lane["status"]=lane["read_status"]="unavailable";lane["reason"]="not installed";lane["query_report"]=None
        lane["read_median_seconds"]=None;lane["read_trials_seconds"]=[]
        for l in x["lanes"]:
            for c in l["query_cases"]:
                c["status"]="unavailable";c["reason"]="only one lane";c["median_count_or_statistics_seconds"]=c["median_first_page_seconds"]=None
        s=q.validated_report(x,**KW);self.assertEqual(s["qualification"],"hold");self.assertEqual(len(s["valid_equal_read_lanes"]),1)
    def test_explorer_mismatch_no_rank(self):
        x=fixture();lane=x["lanes"][1];raw=lane["query_report"]["cases"][-1];raw["expected_explorer_sha256"]=raw["observed_explorer_sha256"]=A
        lane["query_cases"][-1]["explorer_sha256"]=A
        with self.assertRaisesRegex(ValueError,"timed lanes not equal"):q.validated_report(x,**KW)

if __name__=="__main__":unittest.main()
