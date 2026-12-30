import argparse
import json
import sys


def active_items(path):
    with open(path, encoding="utf-8") as handle:
        return sorted((row for row in json.load(handle) if row["active"]), key=lambda row: row["name"])


def main():
    cli = argparse.ArgumentParser()
    cli.add_argument("dataset")
    args = cli.parse_args()
    print(json.dumps(active_items(args.dataset), ensure_ascii=False))


if __name__ == "__main__":
    main()
