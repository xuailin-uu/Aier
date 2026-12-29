"""Hand-scored inputs independent of model behavior and benchmark questions."""
import unittest

from judge import answer_units, payload, validate


def row(answer, texts=("手册 v1 规定开放 7 日。", "手册 v2 规定开放 9 日。"), question="开放几日？"):
    return {"result": {"answer": answer}, "case": {"question": question},
            "passages": {n: {"text": text} for n, text in enumerate(texts, 1)}}


def audit(record, *pairs):
    verdict = {"context": [2] * len(record["passages"]), "answer": 2,
               "labels": [{"kind": k, "support": i} for k, i in pairs], "reason": ""}
    scores, _ = validate(record, verdict)
    return scores, verdict


class JudgeReview(unittest.TestCase):
    def test_models_only_see_problem_passages_and_answer_without_methods_or_gold(self):
        item = row("7 日。[K1]")
        item["case"]["answer"] = "unseen answer"
        item["job"] = {"group": "hidden group"}
        body = payload(item)["messages"][-1]["content"]
        self.assertNotIn("unseen answer", body)
        self.assertNotIn("hidden group", body)
        self.assertIn("7 日", body)
        self.assertNotIn("[K1]", body)

    def test_unsupported_wrong_version_is_not_scored_as_faithful(self):
        scores, verdict = audit(row("[K1] 7 日", question="v2 开放几日？"), (0, 1))
        self.assertEqual(scores["faithfulness"], 0)
        self.assertEqual(scores["claimCitationCoverage"], 0)
        self.assertTrue(scores["reviewFlags"])
        self.assertEqual(verdict["labels"][0]["support"], 1)

    def test_two_claims_correct_fact_with_misattributed_citation(self):
        result, _ = audit(row("[K1] v1 开放 7 日。\n[K1] v2 开放 9 日。"), (0, 1), (0, 2))
        self.assertEqual(result["claimCount"], 2)
        self.assertEqual(result["faithfulness"], 1)
        self.assertEqual(result["citationSupport"], .5)

    def test_no_statement_cannot_get_perfect_faithfulness(self):
        result, _ = audit(row("请指明版本？", texts=()), (4, 0))
        self.assertIsNone(result["faithfulness"])
        self.assertIsNone(result["conciseness"])
        self.assertIsNone(result["contextRelevance"])
        self.assertEqual(result["claimCount"], 0)

    def test_answer_spans_stay_with_their_markers(self):
        self.assertEqual(answer_units("7 日。[K1]")[0]["refs"], [1])
        self.assertEqual(answer_units("[K1]甲。\n[K2]乙。")[1]["refs"], [2])
        result, verdict = audit(row("[K1] v1，7 日。说明。"), (0, 1), (1, 1), (2, 0))
        self.assertEqual(result["claimCount"], 1)
        self.assertIn("7 日", verdict["claims"][0]["text"])
        self.assertEqual(result["claimCitationCoverage"], 1)

    def test_invented_supports_and_incomplete_assessments_are_rejected(self):
        with self.assertRaises(ValueError):
            audit(row("7 日。"), (0, 8))
        with self.assertRaises(ValueError):
            audit(row("7 日。9 日。"), (0, 1))


if __name__ == "__main__":
    unittest.main()
