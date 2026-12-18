"""Include the finite task and authorization regressions in repository checks."""
from pathlib import Path
import unittest


def load_tests(loader, tests, pattern):
    repo = Path(__file__).resolve().parents[2]
    suite = unittest.TestSuite()
    suite.addTests(unittest.TestLoader().discover(str(repo / "tools/ai-modeling-v1"), pattern="test_*.py"))
    suite.addTests(unittest.TestLoader().discover(str(repo / "tools/mcp-adapter"), pattern="test_task_guard.py"))
    return suite
