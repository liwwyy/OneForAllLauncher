#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/../.."
# This signer belongs to the pinned artifact, even after the repository moves.
attestation_repo=OneForAllLauncher/oneforall-helper-agent
read -r version < packages/oneclient_core/assets/oneforall-eos-agent-version.txt
tag="v$version"
if [[ "$version" = 0.3.0 || "$version" = 0.3.1 ]]; then attestation_repo=liwwyy/oneforall-eos-agent; fi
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

repo=$(gh api repositories/1493989042 --jq .full_name)
case "$repo" in
    liwwyy/oneforall-eos-agent|OneForAllLauncher/oneforall-helper-agent) ;;
    *) printf 'Unexpected EOS agent repository: %s\n' "$repo" >&2; exit 1 ;;
esac
staging=$(mktemp -d "$dir/.download.XXXXXX")
trap 'rm -rf -- "$staging"' EXIT
test "$(gh release view "$tag" --repo "$repo" --json isDraft,isPrerelease \
    --jq '(.isPrerelease or .isDraft) | not')" = true
gh release download "$tag" --repo "$repo" --dir "$staging" \
    --pattern "$file" --pattern agent-release.json --pattern agent-release.json.minisig
digest=$(python3 .github/scripts/verify-eos-agent.py "$staging")
# GitHub no longer serves the pre-transfer attestation for this pinned release.
# Verify its historical provenance with the same signer and source-ref constraints.
proof_dir=".github/attestations/eos-agent-$tag"
if [[ -f "$proof_dir/provenance.jsonl" ]]; then
    ONEFORALL_EOS_ATTESTATION_BUNDLE=${ONEFORALL_EOS_ATTESTATION_BUNDLE:-$proof_dir/provenance.jsonl}
    ONEFORALL_EOS_TRUSTED_ROOT=${ONEFORALL_EOS_TRUSTED_ROOT:-$proof_dir/trusted-root.jsonl}
fi
attestation_args=()
if [[ -n "${ONEFORALL_EOS_ATTESTATION_BUNDLE:-}" ]]; then
    attestation_args+=(--bundle "$ONEFORALL_EOS_ATTESTATION_BUNDLE")
fi
if [[ -n "${ONEFORALL_EOS_TRUSTED_ROOT:-}" ]]; then
    attestation_args+=(--custom-trusted-root "$ONEFORALL_EOS_TRUSTED_ROOT")
fi
gh attestation verify "$staging/$file" --repo "$attestation_repo" \
    --source-ref "refs/tags/$tag" --signer-workflow "$attestation_repo/.github/workflows/prerelease.yml" \
    --deny-self-hosted-runners "${attestation_args[@]}" >&2
printf '%s\n' "$digest" > "$staging/verified.sha256"
mv "$staging/"* "$dir/"
printf '%s\n' "$dir/$file"
