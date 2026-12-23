#!/usr/bin/env python3
"""Tests for the tag choice in image-updates.py (no network). Run: python3 -I scripts/test_image_updates.py"""
import importlib.util
import unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location("image_updates", Path(__file__).with_name("image-updates.py"))
iu = importlib.util.module_from_spec(spec)
spec.loader.exec_module(iu)


def release(tag, prerelease=False):
    return {"tag_name": tag, "prerelease": prerelease}


class PreReleases(unittest.TestCase):
    TAGS = ["3.7.4", "3.7.5", "3.8.0", "3.8.1", "4.0.0"]

    def test_a_pre_release_is_not_offered(self):
        pre = iu.prerelease_versions([release("n8n@3.8.1", True), release("n8n@3.8.0", True), release("n8n@3.7.5"),
                                      release("n8n@4.0.0", True)])
        same, major, _ = iu.candidates(self.TAGS, "3.7.4", pre)
        self.assertEqual(same[1], "3.7.5")
        self.assertIsNone(major)

    def test_a_suffixed_tag_does_not_hide_the_final_version(self):
        self.assertEqual(iu.prerelease_versions([release("v2.0.0-rc.1", True), release("v2.0.0-rc1", True)]), set())

    def test_a_stable_release_wins_over_a_pre_release_of_the_same_version(self):
        self.assertEqual(iu.prerelease_versions([release("chart-1.2.3", True), release("v1.2.3")]), set())

    def test_no_release_list_skips_nothing(self):
        self.assertEqual(iu.prerelease_versions(None), set())


if __name__ == "__main__":
    unittest.main()
