"""Measurement admission must not hide unknown or busy controls."""
import unittest
from check_benchmark_environment import admitted


class Admission(unittest.TestCase):
    def test_all_quiet_controls_required(self):
        self.assertTrue(admitted([dict(load_1m=2.0,quiet=True)]*3,8))
        self.assertFalse(admitted([dict(load_1m=2.0,quiet=True),dict(load_1m=7.0,quiet=True)],8))
        self.assertFalse(admitted([dict(load_1m=1.0,quiet=False)],8))

    def test_unknown_or_empty_controls_never_qualify(self):
        for samples,cores in [([],8),([dict(quiet=True)],8),([dict(load_1m=None,quiet=True)],8),([dict(load_1m=0,quiet=True)],0),([dict(load_1m=True,quiet=True)],8),([dict(load_1m=-1,quiet=True)],8)]:
            self.assertFalse(admitted(samples,cores))


if __name__=='__main__':unittest.main()
