#!/usr/bin/env bash
# Fill the kb-test Kitchen Brain with a made-up household: no real data.
# Uses only the public HTTP routes, so the inventory rules and history are real.
# Run once after `up` on a fresh volume (re-running adds a little more history).
set -euo pipefail
BASE="${KB_TEST_URL:-http://127.0.0.1:8611}"
BASE="${BASE%/}"
# This writes made-up data. Only ever into kb-test on this machine (port 8611):
# never kitchen-prod (8600), kitchen-brain-dev, or anything on another host.
case "${BASE%/}" in
  http://127.0.0.1:8611 | http://localhost:8611) ;;
  *) echo "seed.sh: refusing to seed $BASE (only http://127.0.0.1:8611 or http://localhost:8611)" >&2; exit 2 ;;
esac
WHO="Seed"
KEY="${KB_TEST_API_KEY:-$(sed -n 's/^KB_TEST_API_KEY=//p' "$(dirname "$0")/.env")}"
H=(-sf -H 'content-type: application/json' -H "x-who: $WHO" -H "x-api-key: $KEY")

until curl -sf "$BASE/healthz" >/dev/null; do sleep 1; done

id_of()   { curl "${H[@]}" -G "$BASE/api/v1/inventory" --data-urlencode "item=$1" | jq -r '.item.id // error("not in catalog: \(.)")'; }
list_of() { curl "${H[@]}" "$BASE/api/v1/lists" | jq -r --arg n "$1" '.[] | select(.name == $n) | .id'; }
add()     { curl "${H[@]}" -X POST "$BASE/api/v1/lists/$(list_of "$1")/items" -d "$(jq -nc --arg i "$2" '{item: $i}')" >/dev/null; }
stock()   { curl "${H[@]}" -X POST "$BASE/api/v1/stock/$(id_of "$1")" -d "{\"state\":\"$2\"}" >/dev/null; }

# Every pantry staple starts as "have it".
curl "${H[@]}" -X POST "$BASE/api/v1/stock/baseline" >/dev/null

# Out of a few things: they go on the lists.
add "Fred Meyer" "Oat Milk"
add "Fred Meyer" "Eggs"
add "Fred Meyer" "Bananas"
add "Fred Meyer" "Sourdough Bread"
add "Costco" "Paper Towels"
add "Costco" "Dishwasher Pods"
add "Target" "Trash Bags"
add "Natural Grocers" "Nutritional Yeast"

# Running low on some (shown under "If you're there").
stock "Peanut Butter" LOW
stock "Olive Oil" LOW

# Bought a couple without a list.
stock "Coffee" BOUGHT

# The made-up example recipes, for "what can we make tonight".
curl "${H[@]}" -X POST "$BASE/api/v1/recipes/examples" >/dev/null

echo "kb-test seeded:"
curl "${H[@]}" "$BASE/api/v1/stock" | jq -r 'group_by(.state) | map("\(.[0].state): \(length)") | .[]'
for l in "Fred Meyer" "Costco" "Target" "Natural Grocers"; do
  echo "$l: $(curl "${H[@]}" "$BASE/api/v1/lists/$(list_of "$l")" | jq -r '[.items[] | select(.checked | not) | .name] | join(", ")')"
done
