#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/../.."
repo=liwwyy/oneforall-eos-agent
read -r version < packages/oneclient_core/assets/oneforall-eos-agent-version.txt
tag="v$version"
file="oneforall-eos-agent-$version.jar"
dir="${1:-${XDG_CACHE_HOME:-$HOME/.cache}/oneforall/agent-builds/$tag}"
mkdir -p "$dir"
dir=$(cd "$dir" && pwd)
if [[ -f "$dir/verified.sha256" ]] &&
    digest=$(python3 .github/scripts/verify-eos-agent.py "$dir") &&
    [[ "$digest" = "$(cat "$dir/verified.sha256")" ]]; then
    printf '%s\n' "$dir/$file"
    exit
fi

staging=$(mktemp -d "$dir/.download.XXXXXX")
trap 'rm -rf -- "$staging"' EXIT
test "$(gh release view "$tag" --repo "$repo" --json isDraft,isPrerelease \
    --jq '.isPrerelease and (.isDraft | not)')" = true
gh release download "$tag" --repo "$repo" --dir "$staging" \
    --pattern "$file" --pattern agent-release.json --pattern agent-release.json.minisig
digest=$(python3 .github/scripts/verify-eos-agent.py "$staging")
gh attestation verify "$staging/$file" --repo "$repo" \
    --source-ref "refs/tags/$tag" --signer-workflow "$repo/.github/workflows/prerelease.yml" \
    --deny-self-hosted-runners >&2
printf '%s\n' "$digest" > "$staging/verified.sha256"
mv "$staging/"* "$dir/"
printf '%s\n' "$dir/$file"
