"""``python -m wm.survey [--responses path]``：打开调查界面。"""

from __future__ import annotations

import argparse
import sys
from pathlib import Path

from wm.survey.window import run


def main() -> int:
    parser = argparse.ArgumentParser(prog="python -m wm.survey")
    parser.add_argument("--responses", type=Path, default=None, help="结果文件路径（JSONL）")
    args = parser.parse_args()
    return run(sys.argv[:1], args.responses)


if __name__ == "__main__":
    sys.exit(main())
