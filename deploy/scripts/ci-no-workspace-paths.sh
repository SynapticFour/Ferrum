#!/usr/bin/env bash
# No tracked symlink may point outside the repository.
#
# A symlink to an absolute path is a path on whoever's machine made it. It cannot
# resolve anywhere else, and it travels silently: `node_modules/` in .gitignore has a
# trailing slash, so it matches directories, and a symlink is a file. One such link
# reached a release tag and broke the UI image build, because the Docker context
# copied it over the directory npm had just made.
set -euo pipefail
bad=0
while IFS= read -r f; do
  target=$(git cat-file -p "$(git rev-parse "HEAD:$f")")
  case "$target" in
    /*) echo "tracked symlink points outside the repository: $f -> $target"; bad=1 ;;
    *)  if ! ( cd "$(dirname "$f")" && [ -e "$(basename "$f")" ] ); then
          echo "tracked symlink does not resolve inside the repository: $f -> $target"; bad=1
        fi ;;
  esac
done < <(git ls-files -s | awk '$1=="120000"{ $1=$2=$3=""; sub(/^ +/,""); print }')
[ "$bad" -eq 0 ] || { echo "Remove the link, or commit the file itself."; exit 1; }
echo "no tracked symlink leaves the repository"
