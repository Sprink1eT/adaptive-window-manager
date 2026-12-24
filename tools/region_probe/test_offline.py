"""合成输入，离线执行时不绑定任何系统 API。"""

import unittest

from probe import caption_strip, unique_panel


class TestRegions(unittest.TestCase):
    def test_caption_needs_an_unbroken_strip(self):
        self.assertIsNone(caption_strip(0, 0, 90, 20, lambda x, y: (x, y) != (32, 10)))
        self.assertIsNone(caption_strip(0, 0, 200, 0, lambda x, y: True))
        self.assertEqual(caption_strip(0, 0, 100, 20, lambda x, y: x >= 22), (24, 7, 64, 7))

    def test_panel_is_only_a_candidate(self):
        left, right = (10, 20, 120, 220), (140, 20, 120, 220)
        self.assertEqual(unique_panel([left]), left)
        self.assertEqual(unique_panel([right]), right)
        self.assertIsNone(unique_panel([]))
        # 完全相同的结构，目标可能在左也可能在右。任何固定选边都会错一次。
        observed = [left, right]
        for intended in [left, right]:
            self.assertIn(intended, observed)
            self.assertIsNone(unique_panel(observed))


if __name__ == "__main__":
    unittest.main()
