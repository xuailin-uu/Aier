#!/usr/bin/env bash
# Opt-in WSL tools, shared read-only with the sandbox. Publish only a complete bundle.
set -euo pipefail
base="$(getent passwd "$(id -u)" | cut -d: -f6)/.local/share/tools-desktop"
dest="$base/document-python"
mkdir -p "$base"
validator="$(dirname "$0")/verify_pdf_layout.py"
if [[ -e "$dest" ]]; then
    /usr/bin/python3 -I -c 'import sys; sys.path.insert(0, sys.argv[1]); import pymupdf, PIL, docx, pptx, openpyxl, reportlab, numpy' "$dest"
    install -m 0644 "$validator" "$dest/verify_pdf_layout.py"
    exit
fi
stage=$(mktemp -d "$base/document-python.XXXXXXXX")
trap 'rm -rf -- "$stage"' EXIT
/usr/bin/python3 -I -m pip install --disable-pip-version-check --no-cache-dir --only-binary=:all: --target "$stage" \
    numpy==2.2.6 PyMuPDF==1.28.2 Pillow==12.3.0 python-docx==1.2.0 python-pptx==1.0.2 openpyxl==3.1.5 reportlab==4.4.4
/usr/bin/python3 -I -c 'import sys; sys.path.insert(0, sys.argv[1]); import pymupdf, PIL, docx, pptx, openpyxl, reportlab, numpy' "$stage"
install -m 0644 "$validator" "$stage/verify_pdf_layout.py"
chmod -R a+rX "$stage"
mv -T "$stage" "$dest"
trap - EXIT
