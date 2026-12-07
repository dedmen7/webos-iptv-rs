"""Find dialogue timestamps for subtitle-profile from local 16 kHz mono PCM."""

import argparse
import json
import re
import sys
from collections import defaultdict
from pathlib import Path

from vosk import KaldiRecognizer, Model, SetLogLevel


TIMESTAMP = r"\d{2}:\d{2}:\d{2}[,.]\d{3}"
SUBTITLE = re.compile(
    rf"({TIMESTAMP})\s*-->\s*{TIMESTAMP}[^\n]*\n(.+?)(?=\n\s*\n|\Z)",
    re.DOTALL,
)


def seconds(timestamp):
    hours, minutes, seconds_value = timestamp.replace(",", ".").split(":")
    return int(hours) * 3600 + int(minutes) * 60 + float(seconds_value)


def reference_phrases(subtitle_file, start):
    subtitles = subtitle_file.read_text(encoding="utf-8-sig", errors="replace")
    phrases = defaultdict(list)
    for timestamp, text in SUBTITLE.findall(subtitles):
        time = seconds(timestamp)
        if not start - 120 <= time <= start + 240:
            continue
        spoken = re.sub(r"<[^>]*>|\[[^\]]*\]|\([^)]*\)", " ", text)
        words = re.findall(r"[a-z0-9]+(?:'[a-z]+)?", spoken.lower())
        for position in range(min(len(words), 2)):
            for length in (3, 4, 5):
                phrase = tuple(words[position : position + length])
                if len(phrase) == length and time not in phrases[phrase]:
                    phrases[phrase].append(time)
    return phrases


def recognize(model):
    SetLogLevel(-1)
    recognizer = KaldiRecognizer(Model(str(model)), 16000)
    recognizer.SetWords(True)
    words = []
    while block := sys.stdin.buffer.read(8000):
        if recognizer.AcceptWaveform(block):
            words.extend(json.loads(recognizer.Result()).get("result", []))
    words.extend(json.loads(recognizer.FinalResult()).get("result", []))
    return words


def find_anchors(heard, phrases, start):
    words = [word["word"] for word in heard]
    matched = set()
    for index, word in enumerate(heard):
        video_time = start + word["start"]
        for length in (5, 4, 3):
            phrase = tuple(words[index : index + length])
            if len(phrase) != length:
                continue
            times = phrases.get(phrase, [])
            if len(times) != 1 or times[0] in matched:
                continue
            matched.add(times[0])
            yield [times[0], round(video_time, 3), length]
            break


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("subtitle", type=Path)
    parser.add_argument("model", type=Path)
    parser.add_argument("start", type=float, help="Start of the audio excerpt in the video")
    args = parser.parse_args()
    heard = recognize(args.model)
    phrases = reference_phrases(args.subtitle, args.start)
    print(json.dumps({"start": args.start, "points": list(find_anchors(heard, phrases, args.start))}))


if __name__ == "__main__":
    main()
