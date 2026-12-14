# Verify the pinned artifact both on reuse and before promoting a new download.
fetch_verified() (
  dest=$1
  expected=$2
  url=$3
  if [ -f "$dest" ] && [ "$(shasum -a 256 "$dest" | cut -d' ' -f1)" = "$expected" ]; then
    return
  fi
  pending=$(mktemp "$dest.XXXXXX")
  trap 'rm -f "$pending"' EXIT
  curl --fail --location --retry 2 --output "$pending" "$url"
  [ "$(shasum -a 256 "$pending" | cut -d' ' -f1)" = "$expected" ] || { echo "SHA-256 mismatch: $dest" >&2; exit 1; }
  mv "$pending" "$dest"
  trap - EXIT
)
