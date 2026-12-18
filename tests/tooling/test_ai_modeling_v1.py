"""Include the finite task and authorization regressions in repository checks."""
import os
from pathlib import Path
import unittest


def load_tests(loader, tests, pattern):
    repo = Path(__file__).resolve().parents[2]
    suite = unittest.TestSuite()
    suite.addTests(unittest.TestLoader().discover(str(repo / "tools/ai-modeling-v1"), pattern="test_*.py"))
    # task_guard.py locks with fcntl, so these only exist on Unix hosts.
    if os.name == "posix":
        suite.addTests(unittest.TestLoader().discover(str(repo / "tools/mcp-adapter"), pattern="test_task_guard.py"))
    return suite
