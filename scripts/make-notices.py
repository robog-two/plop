"""Writes the third-party notices file. Run it through scripts/make-notices.sh.

    make-notices.py METADATA_JSON LINKED_CRATES HOST_TRIPLE OUTPUT

Every license text comes from a crate's own source folder or from licenses/.
The script stops rather than leave something out: on a license that does not
allow distribution, on a crate it has no text for, or on an ONNX Runtime
version other than the one the stored texts belong to.
"""

import json
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

# Licenses that allow shipping a closed or public domain binary with a notice.
# MPL-2.0 is copyleft for its own files only and needs a pointer to the source.
ALLOWED = {
    "0BSD", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "BSL-1.0", "CC0-1.0",
    "ISC", "MIT", "MIT-0", "MPL-2.0", "Unicode-3.0", "Unlicense", "Zlib",
}

LICENSE_FILE = re.compile(r"^(licen[sc]e|copying|copyright|notice|unlicense)", re.I)
# Folders whose license files cover things that are not built into the app.
SKIPPED_FOLDERS = {"tests", "test", "examples", "benches", "docs", "target"}
# AccessKit marks some files as derived from Chromium but does not ship the
# Chromium license with the crates.
CHROMIUM_DERIVED = {"accesskit_consumer", "accesskit_macos"}


def read(*parts):
    with open(os.path.join(*parts), encoding="utf-8", errors="replace") as f:
        return f.read().replace("\r\n", "\n").strip("\n") + "\n"


def allowed(expression):
    """Whether an SPDX expression can be met using only ALLOWED licenses."""
    tokens = re.findall(r"\(|\)|[^\s()]+", expression.replace("/", " OR "))
    position = 0

    def peek():
        return tokens[position] if position < len(tokens) else None

    def take():
        nonlocal position
        position += 1
        return tokens[position - 1]

    def either():
        result = both()
        while peek() == "OR":
            take()
            other = both()
            result = result or other
        return result

    def both():
        result = one()
        while peek() == "AND":
            take()
            other = one()
            result = result and other
        return result

    def one():
        token = take()
        if token == "(":
            result = either()
            take()
            return result
        if peek() == "WITH":  # An exception only adds permissions.
            take()
            take()
        return token in ALLOWED

    return either()


def license_files(folder):
    """Paths of license files in a crate, relative to its folder."""
    found = []
    for current, folders, files in os.walk(folder):
        folders[:] = sorted(d for d in folders if d not in SKIPPED_FOLDERS)
        for name in sorted(files):
            if LICENSE_FILE.match(name) and not name.endswith(".rs"):
                found.append(os.path.relpath(os.path.join(current, name), folder))
    return found


class Texts:
    """License texts, each stored once however many crates share it."""

    def __init__(self):
        self.numbers = {}
        self.entries = []

    def add(self, text, label):
        key = " ".join(text.split())
        if key not in self.numbers:
            self.numbers[key] = len(self.entries)
            self.entries.append((label, text))
        return "T%d" % (self.numbers[key] + 1)


def crate_entry(package, texts):
    """The lines listing one crate, and whether it shipped without a license."""
    name, version = package["name"], package["version"]
    folder = os.path.dirname(package["manifest_path"])
    expression = package["license"] or ""
    if not expression or not allowed(expression):
        raise SystemExit(
            "%s %s: license %r does not allow distribution, or is unknown. "
            "Check it before releasing." % (name, version, expression))

    # Texts put in licenses/crates/NAME replace what a crate is missing.
    supplied = os.path.join(ROOT, "licenses", "crates", name)
    source = supplied if os.path.isdir(supplied) else folder
    refs = [texts.add(read(source, path), "%s: %s" % (name, path))
            for path in license_files(source)]

    lines = ["%s %s" % (name, version), "  License: %s" % expression]
    if package.get("authors"):
        lines.append("  Authors: %s" % ", ".join(package["authors"]))
    if package.get("repository"):
        lines.append("  Source: %s" % package["repository"])
    if package.get("source") is None:
        lines.append("  This is a copy of the published crate, changed for Plop to "
                     "build with Rust 1.98 stable.")
    if "MPL-2.0" in expression:
        lines.append("  The source code of this component is available from "
                     "https://crates.io/api/v1/crates/%s/%s/download" % (name, version))

    missing = not refs
    if missing:
        choices = re.split(r"\s+OR\s+|/|\s+", expression)
        if "Apache-2.0" in choices:
            refs = [texts.add(read(ROOT, "licenses", "Apache-2.0.txt"), "Apache License 2.0")]
            used = "Used under the Apache License 2.0."
        elif expression == "MIT":
            refs = [texts.add(read(ROOT, "licenses", "MIT-terms.txt"), "MIT license terms")]
            used = "Used under the MIT license, copyright by the authors of the crate."
        else:
            raise SystemExit("%s %s: no license text for %r" % (name, version, expression))
        lines.append("  The published crate has no license file. %s" % used)
    if name in CHROMIUM_DERIVED:
        lines.append("  Parts are derived from Chromium.")
        refs.append(texts.add(read(ROOT, "licenses", "chromium", "LICENSE"), "Chromium"))
    lines.append("  Texts: %s" % ", ".join(refs))
    return "\n".join(lines), missing


def onnx_version(sys_crate, host):
    """The ONNX Runtime version that ort-sys downloads for this machine."""
    for line in read(sys_crate, "build", "download", "dist.tsv").splitlines():
        match = re.search(r"/ms@([0-9.]+)/", line)
        if line.startswith(host) and match:
            return match.group(1)
    raise SystemExit("ort-sys lists no ONNX Runtime download for %s" % host)


def section(title):
    return "\n%s\n%s\n%s\n" % ("=" * 72, title, "=" * 72)


def main(metadata_path, linked_path, host, output):
    with open(metadata_path, encoding="utf-8") as f:
        metadata = json.load(f)
    packages = {(p["name"], "v" + p["version"]): p for p in metadata["packages"]}
    own = set(metadata["workspace_members"])
    with open(linked_path, encoding="utf-8") as f:
        wanted = {tuple(line.split()[:2]) for line in f if line.strip()}
    linked = sorted((packages[key] for key in wanted), key=lambda p: (p["name"], p["version"]))
    linked = [p for p in linked if p["id"] not in own]
    by_name = {p["name"]: p for p in linked}

    stored = read(ROOT, "licenses", "onnxruntime", "VERSION").strip()
    built = onnx_version(os.path.dirname(by_name["ort-sys"]["manifest_path"]), host)
    if built != stored:
        raise SystemExit(
            "The app links ONNX Runtime %s but licenses/onnxruntime holds the texts "
            "of %s. Replace them with the files from that release." % (built, stored))

    revision = re.search(r"^rev=([0-9a-f]+)$", read(ROOT, "scripts", "fetch-model.sh"), re.M)
    if not revision:
        raise SystemExit("scripts/fetch-model.sh no longer pins the model revision")

    texts = Texts()
    apache = texts.add(read(ROOT, "licenses", "Apache-2.0.txt"), "Apache License 2.0")
    entries, missing = [], []
    for package in linked:
        entry, bare = crate_entry(package, texts)
        entries.append(entry)
        if bare:
            missing.append("%s %s (%s)" % (package["name"], package["version"], package["license"]))

    out = ["Third-party notices for Plop\n\n"
           "Plop is dedicated to the public domain (CC0 1.0) by Sam Knight. It includes\n"
           "the software and model below, which keep their own licenses. Texts marked\n"
           "T1, T2 and so on are printed once each, near the end of this file.\n"]

    out.append(section("Embedding model"))
    out.append("IBM Granite Embedding Small English r2\n"
               "  By the Granite Embedding Team, IBM\n"
               "  License: Apache-2.0 (%s)\n"
               "  Source: https://huggingface.co/ibm-granite/granite-embedding-small-english-r2\n"
               "  ONNX conversion and quantization by onnx-community, unchanged by Plop:\n"
               "  https://huggingface.co/onnx-community/granite-embedding-small-english-r2-ONNX\n"
               "  Revision: %s\n" % (apache, revision.group(1)))

    out.append(section("Native libraries"))
    out.append("ONNX Runtime %s, Copyright (c) Microsoft Corporation, MIT license.\n"
               "  Its license and its own third-party notices are at the end of this file.\n\n"
               "SQLite, built from the source in libsqlite3-sys, is in the public domain.\n\n"
               "Oniguruma is built from the source in onig_sys, listed below with its license.\n\n"
               "The Rust standard library, Copyright (c) The Rust Project Contributors,\n"
               "  MIT or Apache-2.0. Its notices are at the end of this file.\n" % stored)

    out.append(section("Rust crates"))
    out.append("\n\n".join(entries) + "\n")

    out.append(section("License texts"))
    for number, (label, text) in enumerate(texts.entries, 1):
        out.append("\n---- T%d (%s) ----\n\n%s" % (number, label, text))

    for title, parts in [
        ("Rust standard library: COPYRIGHT", ("rust-std", "COPYRIGHT")),
        ("Rust standard library: MIT license", ("rust-std", "LICENSE-MIT")),
        ("ONNX Runtime: LICENSE", ("onnxruntime", "LICENSE")),
        ("ONNX Runtime: ThirdPartyNotices.txt", ("onnxruntime", "ThirdPartyNotices.txt")),
    ]:
        out.append(section(title))
        out.append(read(ROOT, "licenses", *parts))

    with open(output, "w", encoding="utf-8") as f:
        f.write("".join(out))

    print("Wrote %s: %d crates, %d license texts" % (output, len(entries), len(texts.entries)))
    if missing:
        print("No license file in the published crate (standard terms used):", file=sys.stderr)
        for crate in missing:
            print("  " + crate, file=sys.stderr)


if __name__ == "__main__":
    main(*sys.argv[1:])
