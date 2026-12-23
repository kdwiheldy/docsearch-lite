#!/usr/bin/env bash
# Regenerates EVIDENCE.md from real runs: `cargo test`, then curl against `docker compose up`.
# Usage: scripts/generate_evidence.sh   (resets the Docker volume, so the index starts empty)
set -uo pipefail
cd "$(dirname "$0")/.."
OUT=EVIDENCE.md
B=localhost:8080
pj() { python3 -c "import json,sys; print(json.dumps(json.load(sys.stdin), indent=2, ensure_ascii=False))"; }
run() { # run <description> <curl args...> : prints command, then pretty JSON + status
  local cmd="curl -s $*"
  echo '```console'
  echo "\$ $cmd"
  local body status
  body=$(eval "curl -s -w '\n%{http_code}' $*")
  status=$(echo "$body" | tail -1); body=$(echo "$body" | sed '$d')
  echo "$body" | pj
  echo "# HTTP $status"
  echo '```'
}

docker compose down -v >/dev/null 2>&1
{
echo "# Evidence"
echo
echo "All output below was produced by real runs on $(date '+%Y-%m-%d') (macOS, Docker $(docker version --format '{{.Server.Version}}'), $(rustc --version | cut -d' ' -f1-2)). Requests were sent with \`curl\` to the service started by \`docker compose up --build\`, using the five documents in \`sample_docs/\`. JSON responses are pretty-printed; nothing else is edited. Regenerate with \`scripts/generate_evidence.sh\`."
echo
echo "## 1. Test suite (\`cargo test\`)"
echo
echo '```console'
echo '$ cargo test'
cargo test 2>&1 | grep -E "^(running|test |test result)|Running" | sed -E 's#\(/[^)]*\)##'
echo '```'
echo
echo "## 2. Start the service (\`docker compose up --build\`)"
echo
docker compose up -d --build >/dev/null 2>&1; sleep 3
echo '```console'
echo '$ docker compose up --build'
docker compose logs --no-log-prefix 2>&1 | grep -E "Loaded|Starting DocSearch|starting service" | sed -E 's/^\[[^]]*\] *//'
echo '```'
echo
echo "## 3. \`GET /health\` on an empty index"
echo
run "$B/health"
echo
echo "## 4. \`POST /ingest\` the sample folder"
echo
echo "Five documents (3 English, 2 Indonesian) become 18 overlapping chunks."
echo
run "-X POST $B/ingest -H 'Content-Type: application/json' -d '{\"path\": \".\"}'"
echo
run "$B/health"
echo
echo "## 5. \`GET /search\`"
echo
echo "### English query: ranking across documents"
echo
echo "\`ALS.txt\` mentions *computer vision* and *camera* and is the shortest matching chunk, so it ranks first; \`SCM.txt\` only matches *camera*."
echo
run "'$B/search?q=computer%20vision%20camera&k=3'"
echo
echo "### Indonesian query: overlapping chunks and offsets"
echo
echo "All hits come from the one long Indonesian document. Chunk 3 (\`[0..482)\`) ranks first because it contains both words. Chunk 4 (\`[389..722)\`) starts 93 characters before chunk 3 ends: the 100-character overlap, moved forward to the next word boundary."
echo
run "'$B/search?q=chunking%20dokumen&k=3'"
echo
echo "### More queries (same API, condensed to file / chunk / offsets / score)"
echo
echo "| Query | Results (file, chunk id, \`[start..end)\`, score) | What it shows |"
echo "| --- | --- | --- |"
row() {
  local q="$1" note="$2"
  local res
  res=$(curl -s "$B/search?q=$(python3 -c "import urllib.parse,sys;print(urllib.parse.quote(sys.argv[1]))" "$q")&k=3" | python3 -c "
import json,sys
d=json.load(sys.stdin)
print('<br>'.join(f\"\`{r['file_name']}\` #{r['chunk_id']} \`[{r['start_offset']}..{r['end_offset']})\` {r['score']:.4f}\" for r in d['results']) or '*(no results)*')")
  echo "| \`$q\` | $res | $note |"
}
row "offline" "A term shared by an English and two Indonesian documents matches all three"
row "OFFLINE!!" "Case and punctuation are normalized: same results as \`offline\`"
row "tes kraepelin" "Indonesian query finds the Indonesian document"
row "warehouse lighting" "English query finds the English document"
row "masing" "Finds \`masing-masing\`: hyphenated reduplication is searchable by its base word"
row "blockchain" "No match: \`200\` with an empty list"
echo
echo "### Offsets reproduce the snippet exactly"
echo
echo "For every hit of a query, the snippet equals \`content.chars()[start_offset..end_offset)\` of the document returned by \`GET /documents/{id}\`:"
echo
echo '```console'
echo "\$ # offset check from scripts/generate_evidence.sh, query: computer vision camera"
python3 - "$B" <<'PY'
import json, sys, urllib.request
base = "http://" + sys.argv[1]
hits = json.load(urllib.request.urlopen(base + "/search?q=computer%20vision%20camera&k=10"))["results"]
for h in hits:
    doc = json.load(urllib.request.urlopen(f"{base}/documents/{h['document_id']}"))
    ok = doc["content"][h["start_offset"]:h["end_offset"]] == h["snippet"]
    print(f"chunk {h['chunk_id']:>2} {h['file_name']:<10} [{h['start_offset']}..{h['end_offset']}) -> {'MATCH' if ok else 'MISMATCH'}")
PY
echo '```'
echo
echo "## 6. \`GET /documents/{id}\`"
echo
run "$B/documents/1"
echo
echo "## 7. Error handling"
echo
echo "Every error returns the same JSON shape with a specific status code."
echo
for args in \
  "'$B/search?q='" \
  "'$B/search?q=%3F%21'" \
  "'$B/search?q=modbus&k=0'" \
  "'$B/search?q=modbus&k=abc'" \
  "$B/documents/999" \
  "$B/documents/abc" \
  "-X POST $B/ingest -H 'Content-Type: application/json' -d '{\"path\": \"../\"}'" \
  "-X POST $B/ingest -H 'Content-Type: application/json' -d '{\"path\": \"/etc/passwd\"}'" \
  "-X POST $B/ingest -H 'Content-Type: application/json' -d '{\"path\": \"missing.txt\"}'" \
  "-X POST $B/ingest -H 'Content-Type: application/json' -d '{\"folder\": \".\"}'"; do
  run "$args"
  echo
done
echo "Large, non-UTF-8 and empty files are covered by \`tests/api_e2e.rs\` (\`413\` / \`422\` for a single file, listed under \`skipped\` for a folder), since the sample folder is mounted read-only and contains only valid documents."
echo
echo "## 8. Persistence across a restart (stretch goal)"
echo
echo "The container is restarted (the first log line is from the original start, the second from the restart); the index is rebuilt from SQLite on startup and the same query returns identical results."
echo
curl -s "$B/search?q=computer%20vision%20camera&k=3" > /tmp/ds_before.json
docker compose restart >/dev/null 2>&1; sleep 3
echo '```console'
echo '$ docker compose restart'
docker compose logs --no-log-prefix 2>&1 | grep -E "Loaded" | sed -E 's/^\[[^]]*\] *//'
echo '```'
echo
run "$B/health"
echo
curl -s "$B/search?q=computer%20vision%20camera&k=3" > /tmp/ds_after.json
echo '```console'
echo "\$ diff <(search before restart) <(search after restart) && echo identical"
diff /tmp/ds_before.json /tmp/ds_after.json && echo identical
echo '```'
} > "$OUT"
echo "wrote $OUT"
