import unittest

from measures import answer_metrics, char_scores, evidence_groups, match_key, retrieval_metrics


class Measures(unittest.TestCase):
    def setUp(self):
        self.case = dict(
            answer="保留 14 天和 35 天。", expectedAction="answer", keyPoints=["14 天", "35 天"],
            forbidden=["90 天"],
            evidence=[
                dict(documentId="A", quote="14 天", group="E1", grade=3),
                dict(documentId="B", quote="两周", group="E1", grade=2),
                dict(documentId="C", quote="35 天", group="E2", grade=3),
            ],
        )

    def test_first_correct_is_second_and_duplicates_do_not_fill_recall(self):
        hits = [dict(groups=g) for g in [{}, {"E1": 3}, {"E1": 2}, {"E2": 3}]]
        k3 = retrieval_metrics(self.case, hits, 3)
        self.assertEqual(k3["recall"], 0.5)
        self.assertEqual(k3["precision"], 1 / 3)
        self.assertEqual(k3["rr"], 0.5)
        self.assertAlmostEqual(k3["ndcg"], 0.386852807)
        k5 = retrieval_metrics(self.case, hits, 5)
        self.assertEqual(k5["recall"], 1)
        self.assertEqual(k5["precision"], 2 / 5)
        self.assertEqual(k5["returnedPrecision"], 0.5)

    def test_empty_is_distinct_from_not_applicable(self):
        self.assertEqual(retrieval_metrics({"evidence": []}, [], 5), {})
        self.assertEqual(retrieval_metrics(self.case, [], 5)["recall"], 0)
        self.assertIsNone(retrieval_metrics(self.case, [], 5)["returnedPrecision"])

    def test_wrong_document_and_wrong_number_do_not_count(self):
        self.assertFalse(match_key("7天", "17天"))
        self.assertFalse(match_key("35", "350"))
        self.assertTrue(match_key("14 天", "第１４天"))
        self.assertEqual(evidence_groups(self.case, "B", "１４天"), {})
        self.assertEqual(evidence_groups(self.case, "A", "14|天"), {"E1": 3})

    def test_numbers_preserve_releases_fraction_decimal_and_negative_sign(self):
        for word, answer in [("12", "1/2"), ("1/2", "12"), ("5", "1.5"),
                             ("3 米", "-3 米"), ("35", "35%"), ("7", "7/10")]:
            self.assertFalse(match_key(word, answer))
        for word, answer in [("14 天", "v1 14 天"), ("14 天", "v1，14 天"),
                             ("1/2", "概率是 1 / 2。"), ("-3 米", "−3 米")]:
            self.assertTrue(match_key(word, answer))

    def test_citation_is_a_real_locator_not_just_a_number(self):
        hits = {1: dict(groups={"E1": 3}), 2: dict(groups={"E2": 3})}
        bad = answer_metrics(self.case, "保留14天[K1]和35天[K9]", hits, "D")
        self.assertEqual(bad["validCitations"], 0.5)
        self.assertEqual(bad["citationCoverage"], 0.5)
        self.assertEqual(bad["endToEnd"], 0)
        good = answer_metrics(self.case, "保留14天[K1]和35天[K2]", hits, "D")
        self.assertEqual(good["endToEnd"], 1)
        self.assertEqual(good["exactMatch"], 1)

    def test_reference_metrics(self):
        self.assertEqual(char_scores("相同答案", "相同答案"), {"bleu": 1, "rougeL": 1})
        self.assertEqual(char_scores("甲乙", "甲丙")["rougeL"], 0.5)


if __name__ == "__main__":
    unittest.main()
