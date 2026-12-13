"""Typed scan policies. Local desktop, CLI and browser use the same options."""
from dataclasses import asdict, dataclass, replace
from math import isfinite
from os import cpu_count

PROFILES = ("balanced", "quick", "detailed", "cautious", "provenance")
IMAGE_VIEWS = ("adaptive", "single", "double")


@dataclass(frozen=True)
class Options:
    profile: str = "balanced"
    threads: int = 2
    idle_seconds: int = 8
    cache_entries: int = 32
    max_passages: int = 3
    min_words: int = 35
    verdict_words: int = 75
    text_threshold: float = .80
    image_threshold: float = .80
    low_threshold: float = .20
    disagreement: float = .55
    image_views: str = "adaptive"
    thumbnail_side: int = 128
    english_only: bool = True
    strip_urls: bool = False
    strip_repeated_lines: bool = False
    report_passages: bool = True
    metadata: bool = True
    allow_animated: bool = False

    @classmethod
    def parse(cls, raw=None):
        if not isinstance(raw, dict):
            return cls()
        profile = raw.get("profile")
        base = {
            "quick": cls(profile="quick", idle_seconds=4, max_passages=1, image_views="single", text_threshold=.90, image_threshold=.90),
            "detailed": cls(profile="detailed", max_passages=6, image_views="double"),
            "cautious": cls(profile="cautious", text_threshold=.97, image_threshold=.95, verdict_words=100, image_views="double"),
            "provenance": cls(profile="provenance", idle_seconds=4),
        }.get(profile, cls()) if isinstance(profile, str) else cls()
        values = {}
        for key, limits in {
            "threads": (1, min(4, cpu_count() or 1)),
            "idle_seconds": (2, 45), "cache_entries": (0, 96), "max_passages": (1, 6),
            "min_words": (25, 250), "verdict_words": (35, 450), "thumbnail_side": (64, 512),
            "text_threshold": (.55, .99), "image_threshold": (.55, .99),
            "low_threshold": (.01, .45), "disagreement": (.25, .98),
        }.items():
            v = raw.get(key)
            if type(v) in (int, float) and isfinite(v) and limits[0] <= v <= limits[1]:
                values[key] = type(getattr(base, key))(v)
        for key in ("english_only", "strip_urls", "strip_repeated_lines", "report_passages", "metadata", "allow_animated"):
            if type(raw.get(key)) is bool:
                values[key] = raw[key]
        if raw.get("image_views") in IMAGE_VIEWS:
            values["image_views"] = raw["image_views"]
        return replace(base, **values)

    def as_dict(self):
        return asdict(self)
