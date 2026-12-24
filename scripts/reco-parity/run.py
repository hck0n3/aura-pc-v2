#!/usr/bin/env python3
"""Asks Android's own Kotlin the questions of crates/reco/tests/parity.rs and writes down what it answers.

    python3 scripts/reco-parity/run.py ../aura-hi-res-v2 /path/to/kotlinc crates/reco/tests/parity.txt

The questions of engine_parity.rs (the smart queue) are answered next to it, in engine_parity.txt.

Needs Java and a Kotlin compiler (https://github.com/JetBrains/kotlin/releases). The app itself is not built:
only its pure files are, next to small stand-ins for the Android classes they name (stubs.txt). A last
argument of 1.0 writes every answer instead of a sample; point AURA_PARITY at that file for a full check.
"""
import re
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).parent
SRC = "app/src/main/kotlin/com/music/echo"
REQUEST = (
    "Artist Era Focus Instrumental Intent Karaoke Live Match Moods Personal Query Ranking Reason Recents "
    "Refine Region Spelling StyleGate TypeAhead Words Understood"
).split()
FILES = [f"playlistimport/MusicRequest{n}.kt" for n in REQUEST] + [
    "reco/MusicStyle.kt",
    "reco/GenreLane.kt",
    "reco/StyleContinuity.kt",
    "reco/CollectionContinuation.kt",
    "reco/LiveVersion.kt",
    "reco/ArtistStyleMemory.kt",
    "reco/ArtistLanguageMemory.kt",
    "reco/ArtistPopularity.kt",
    "playback/NoRepeatKey.kt",
    "api/AiPlaylistConstraints.kt",
]
# The smart queue. Where the end of a file needs the phone, only what comes before that line is taken.
ENGINE = {
    "reco/ContextLane.kt": None,
    "reco/ContextPattern.kt": None,
    "reco/ContextProfile.kt": None,
    "reco/ArtistFaith.kt": "    /** The stored [Sources]",
    "reco/SeedSongFaith.kt": None,
    "reco/SeedArtistStudy.kt": None,
    "reco/SeedArtistFirst.kt": None,
    "reco/QueueSignals.kt": None,
    "reco/SessionStyle.kt": None,
    "reco/SkipRunStyle.kt": None,
    "reco/TimeOfDayTaste.kt": None,
    "reco/QueueModel.kt": None,
    "reco/SongMap.kt": "    fun file(context: Context)",
    "reco/SongChainMemory.kt": None,
    "reco/RouteTaste.kt": None,
    "reco/BrowseBurst.kt": None,
    "reco/AffinityEngine.kt": None,
    "reco/SoftDislikeRank.kt": None,
    "reco/ArtistTasteEdits.kt": None,
    "reco/QuickSkipLog.kt": None,
    "reco/SoftLikeLog.kt": "    fun encode(e: Entry)",
    "playback/ArtistSpacing.kt": None,
    "playback/TailRerank.kt": None,
    "playback/SessionMoment.kt": None,
    "playback/QueueEnergy.kt": None,
    "playback/DjStylePicker.kt": "\ninternal enum class DjPairFit(",
    "playback/audio/DjBeatAnalysis.kt": None,
    "reco/ArtistRadioMix.kt": None,
    "reco/SeasonalShelf.kt": None,
    "reco/SuggestionFit.kt": None,
    "reco/TimeCapsule.kt": None,
    "reco/DayMixName.kt": None,
    "reco/WeeklyDiscoveryPlan.kt": None,
    "reco/DailyListPlan.kt": None,
}
PHONE_IMPORTS = ("iad1tya.echo.music.applicationScope", "iad1tya.echo.music.utils.dataStore")
MEMORY = "Map<String, Map<String, Int>>"


def body(path, first):
    """The members of an object from the one named `first` on, without the object's own last brace."""
    lines = path.read_text().split("\n")
    start = next(i for i, l in enumerate(lines) if first in l)
    end = max(i for i, l in enumerate(lines) if l == "}")
    return "\n".join(lines[start:end])


def literals(android):
    """Every text the Android tests use: prompts, titles, artists and genres that once went wrong."""
    found = set()
    for path in (android / "app/src/test/kotlin").rglob("*.kt"):
        name = str(path)
        if "Guard" in name or "Wiring" in name:
            continue
        if not re.search(r"playlistimport|reco/|playback|Constraints", name):
            continue
        for m in re.finditer(r'"((?:[^"\\\n]|\\.)*)"', path.read_text()):
            text = m.group(1).replace('\\"', '"').replace("\\'", "'")
            code = re.search(r"\w\.\w+\(|[{}$\\]|==|&&|\.kt|→|──|AURA_|%d|%s", text)
            if text.strip() and len(text) <= 140 and not code:
                found.add(text)
    return sorted(found)


def main():
    android, kotlin, out = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3]).absolute()
    sample = sys.argv[4] if len(sys.argv) > 4 else "0.012"
    rounds = "1500" if float(sample) >= 1 else "30"
    main_kt = android / SRC
    lib = kotlin / "lib"
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        src = tmp / "src"
        src.mkdir()
        for name in FILES:
            text = (main_kt / name).read_text()
            # Nested type aliases need a newer compiler than the last one with a standalone download.
            text = re.sub(r".*typealias Memory.*\n", "", text)
            text = re.sub(r"\b(ArtistStyleMemory\.)?Memory\b(?=[,)? ])", MEMORY, text)
            (src / Path(name).name).write_text(text)
        for name, stop in ENGINE.items():
            text = (main_kt / name).read_text()
            if stop:
                assert stop in text, f"{name} no longer has {stop!r}"
                text = text[: text.index(stop)] + ("}\n" if stop.startswith(" ") else "")
            # What is stored on the phone is one of the questions.
            text = re.sub(r"    fun storedKnowledge\(.*?\n    \)\n", "", text, flags=re.S)
            text = re.sub(r"Artist(Style|Language)Memory\.Memory\b", MEMORY, text)
            for line in PHONE_IMPORTS:
                text = text.replace(f"import {line}\n", "")
            (src / Path(name).name).write_text(text)
        for i, stub in enumerate((HERE / "stubs.txt").read_text().split("//--\n")):
            (src / f"Stub{i}.kt").write_text(stub)
        gate = (main_kt / "playback/ExactStyleGate.kt").read_text()
        steer = gate[gate.index("internal fun steerFaithQuery(") : gate.index("internal suspend fun MusicService.continuationSearchPage")]
        faith = gate[gate.index("internal const val CONTEXT_ERA_MIN_KNOWN") : gate.index("internal fun faithKnownChristian(")]
        (src / "Faith.kt").write_text(
            "package iad1tya.echo.music.playback\nimport iad1tya.echo.music.reco.*\n" + faith
        )
        (src / "Steer.kt").write_text(
            "package iad1tya.echo.music.playback\nimport iad1tya.echo.music.reco.*\n"
            ""
            "class AutoplayChip { enum class Kind { RELATED, ARTIST, MIX } }\n" + steer[: steer.rindex("}") + 1] + "\n"
        )
        # The search's memory, as far as it only reads text.
        memory = (main_kt / "reco/SearchMemory.kt").read_text()
        rules = (main_kt / "viewmodels/LiveSearchRules.kt").read_text()
        (src / "Search.kt").write_text(
            "package iad1tya.echo.music.reco\nimport iad1tya.echo.music.dislike.*\n"
            "import java.text.Normalizer\nimport kotlin.math.pow\n"
            + rules[rules.index("object LiveSearchRules") : rules.index("    fun isSearchable(")]
            + rules[(at := rules.index("    private fun isCombiningMark(")) : rules.index("\n    }\n", at) + 7] + "}\n"
            + memory[memory.index("object SearchMemory") : memory.index("    fun art(")] + "}\n"
        )
        generator = body(main_kt / "playlistimport/AiPlaylistGenerator.kt", "internal fun soloIdMatch(")
        resolver = body(main_kt / "playlistimport/SongResolver.kt", "internal fun pickSearchHit(")
        (src / "Gen.kt").write_text(
            "package iad1tya.echo.music.playlistimport\n"
            "import java.text.Normalizer\nimport com.music.innertube.models.SongItem\n"
            "object Gen { private const val MAX_PRIMARY_CREDITS = 2\n" + generator + "\n}\n"
            "object SongResolver {\n" + resolver + "\n}\n"
        )
        (tmp / "literals.txt").write_text("\n".join(literals(android)))
        libs = f"{lib}/kotlinx-coroutines-core-jvm.jar"
        run = lambda *a: subprocess.run([str(x) for x in a], check=True)
        kotlinc = kotlin / "bin/kotlinc"
        run(kotlinc, "-nowarn", src, "-cp", libs, "-d", tmp / "base.jar")
        run(
            kotlinc, "-nowarn", HERE / "Main.kt", HERE / "Engine.kt", "-cp", f"{tmp}/base.jar:{libs}",
            f"-Xfriend-paths={tmp}/base.jar", "-d", tmp / "main.jar",
        )
        run(
            "java", "-cp", f"{tmp}/main.jar:{tmp}/base.jar:{lib}/kotlin-stdlib.jar:{libs}",
            "iad1tya.echo.music.playlistimport.MainKt",
            tmp / "literals.txt", HERE / "prompts.txt", out, "8000", sample,
        )
        run(
            "java", "-Duser.timezone=UTC", "-cp", f"{tmp}/main.jar:{tmp}/base.jar:{lib}/kotlin-stdlib.jar:{libs}",
            "iad1tya.echo.music.playback.EngineKt",
            out.with_name("engine_" + out.name), rounds,
        )


main()
