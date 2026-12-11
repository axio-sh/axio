"""The noise rule for the proxy experiment. No binary is built.

    python3 -m unittest discover -s bench
"""

import unittest

import proxy_experiment as exp


class Spread(unittest.TestCase):
    def test_p10_and_p90_on_a_short_run(self):
        got = exp.spread([10, 20, 30, 40, 50])
        self.assertEqual(got["n"], 5)
        self.assertEqual(got["median"], 30)
        self.assertEqual(got["min"], 10)
        self.assertEqual(got["max"], 50)
        self.assertLessEqual(got["p10"], got["median"])
        self.assertGreaterEqual(got["p90"], got["median"])

    def test_none_samples_are_left_out(self):
        got = exp.spread([None, 4.0, None])
        self.assertEqual(got["n"], 1)
        self.assertEqual(got["median"], 4.0)


class Noise(unittest.TestCase):
    def test_a_delta_inside_the_two_one_program_runs_is_noise(self):
        got = exp.judge(10.0, 12.0, 11.0)
        self.assertEqual(got["noise"], 2.0)
        self.assertEqual(got["delta"], 1.0)
        self.assertFalse(got["beyond_noise"])

    def test_a_delta_larger_than_that_gap_is_beyond_noise(self):
        got = exp.judge(10.0, 10.5, 14.0)
        self.assertEqual(got["noise"], 0.5)
        self.assertEqual(got["delta"], 4.0)
        self.assertTrue(got["beyond_noise"])

    def test_equal_medians_are_not_beyond_noise(self):
        got = exp.judge(8.0, 8.0, 8.0)
        self.assertEqual(got["delta"], 0.0)
        self.assertFalse(got["beyond_noise"])


if __name__ == "__main__":
    unittest.main()
