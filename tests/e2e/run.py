"""Runs the end-to-end tests named on its command line as `python3 -m unittest -v --catch` would, then
says how many passed, failed and were skipped (scripts/e2e.sh and tests/ui/test.sh run it).

To unittest a run that skipped every test is OK. Here it fails: it tested nothing. A test that hangs
fails after TEST_TIME, with where it was, and the others go on. Ctrl-C ends the run after the test it
finds, with the counts so far; a second one ends it at once."""

import os
import signal
import sys
import unittest

TEST_TIME = int(os.environ.get("HYPRSEAT_TEST_TIME", 300))  # seconds


class Hung(BaseException):
    """Not an Exception: a test may catch those and go on."""


class Result(unittest.TextTestResult):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        self.passed = 0
        signal.signal(signal.SIGALRM, self.hung)

    @staticmethod
    def hung(_sig, _frame):
        signal.alarm(60)  # what cleans up after the test may hang too
        raise Hung(f"the test was still running after {TEST_TIME} s")

    def startTest(self, test):
        super().startTest(test)
        signal.alarm(TEST_TIME)

    def stopTest(self, test):
        signal.alarm(0)
        super().stopTest(test)

    def addSuccess(self, test):
        super().addSuccess(test)
        self.passed += 1


def main(names):
    sys.stdout.reconfigure(line_buffering=True)  # what a test prints stays by it in a log
    unittest.installHandler()
    suite = unittest.defaultTestLoader.loadTestsFromNames(names)
    result = unittest.TextTestRunner(verbosity=2, resultclass=Result).run(suite)
    # a test that fails and then fails to clean up is one test
    failed = sorted({test.id() for test, _ in result.failures + result.errors})
    # to stderr, as unittest's own report: a test may have left stdout in the middle of a line
    for test in failed:
        print(f"e2e: failed {test}", file=sys.stderr)
    for test, why in result.skipped:
        print(f"e2e: skipped {test.id()}: {why}", file=sys.stderr)
    print(f"e2e: {result.passed} passed, {len(failed)} failed, {len(result.skipped)} skipped", file=sys.stderr)
    if result.shouldStop:  # as if Ctrl-C had not been caught: what called this ends too
        signal.signal(signal.SIGINT, signal.SIG_DFL)
        os.kill(os.getpid(), signal.SIGINT)
    return 0 if result.wasSuccessful() and result.passed else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
