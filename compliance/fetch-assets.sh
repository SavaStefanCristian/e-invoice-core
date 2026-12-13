#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
CACHE_DIR="${SCRIPT_DIR}/cache"
DOWNLOAD_DIR="${CACHE_DIR}/downloads"

for cmd in curl unzip; do
    if ! command -v "${cmd}" >/dev/null 2>&1; then
        echo "[ERROR] Required command '${cmd}' is not installed." >&2
        exit 1
    fi
done

# shellcheck source=compliance/versions.lock
source "${SCRIPT_DIR}/versions.lock"

mkdir -p "${DOWNLOAD_DIR}"

CLEANUP_PATHS=()

cleanup() {
    local path
    for path in "${CLEANUP_PATHS[@]+"${CLEANUP_PATHS[@]}"}"; do
        rm -rf -- "${path}"
    done
}
trap cleanup EXIT

lowercase() {
    printf '%s' "$1" | tr '[:upper:]' '[:lower:]'
}

sha256_file() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | awk '{print $1}'
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | awk '{print $1}'
    else
        echo "[ERROR] Neither sha256sum nor shasum is available." >&2
        exit 1
    fi
}

fetch_and_verify() {
    local url="$1"
    local expected_sha
    expected_sha="$(lowercase "$2")"
    local dest="$3"

    if [[ -d "${dest}" ]]; then
        echo "[ERROR] Expected file at ${dest}, found directory (likely created by Docker before fetch). Remove it and re-run." >&2
        exit 1
    fi

    if [[ -f "${dest}" ]]; then
        local existing_sha
        existing_sha="$(lowercase "$(sha256_file "${dest}")")"
        if [[ "${existing_sha}" == "${expected_sha}" ]]; then
            echo "[ok] Cached & verified: $(basename "${dest}")"
            return 0
        fi
        echo "[warn] Checksum mismatch on cached $(basename "${dest}"); re-downloading..."
        rm -f "${dest}"
    fi

    local tmp="${dest}.tmp.$$"
    CLEANUP_PATHS+=("${tmp}")

    echo "[fetch] ${url}"
    curl --fail --location --silent --show-error --retry 3 --connect-timeout 15 "${url}" -o "${tmp}"

    local actual_sha
    actual_sha="$(lowercase "$(sha256_file "${tmp}")")"
    if [[ "${actual_sha}" != "${expected_sha}" ]]; then
        echo "[ERROR] SHA-256 verification failed for $(basename "${dest}")!" >&2
        echo "  expected: ${expected_sha}" >&2
        echo "  actual:   ${actual_sha}" >&2
        exit 1
    fi

    mv -f "${tmp}" "${dest}"
    echo "[ok] Verified: $(basename "${dest}")"
}

extract_bundle() {
    local zip_path="$1"
    local target_dir="$2"
    local zip_sha
    zip_sha="$(lowercase "$3")"
    local stamp_file="${target_dir}/.sha256"

    if [[ -f "${stamp_file}" ]] && [[ "$(cat "${stamp_file}")" == "${zip_sha}" ]] && [[ -f "${target_dir}/scenarios.xml" ]]; then
        echo "[ok] Already extracted: $(basename "${target_dir}")"
        return 0
    fi

    local stage_dir="${target_dir}.stage.$$"
    CLEANUP_PATHS+=("${stage_dir}")
    rm -rf "${target_dir}" "${stage_dir}"
    mkdir -p "${stage_dir}"

    unzip -q "${zip_path}" -d "${stage_dir}"

    # Flatten single top-level directory (typical for GitHub codeload archives)
    # Portable across Bash 3.2 (macOS) and Bash 4/5 (Linux).
    local top_entries=()
    local entry
    shopt -s dotglob nullglob
    for entry in "${stage_dir}"/*; do
        top_entries+=("${entry}")
    done
    shopt -u dotglob nullglob

    if [[ "${#top_entries[@]}" -eq 1 ]] && [[ -d "${top_entries[0]}" ]]; then
        mv "${top_entries[0]}" "${target_dir}"
        rm -rf "${stage_dir}"
    else
        mv "${stage_dir}" "${target_dir}"
    fi

    if [[ ! -f "${target_dir}/scenarios.xml" ]]; then
        echo "[ERROR] Expected scenarios.xml at root of ${target_dir}" >&2
        exit 1
    fi

    printf '%s\n' "${zip_sha}" > "${stamp_file}"
    echo "[ok] Extracted bundle: $(basename "${target_dir}")"
}

# Guard against Docker accidentally creating a directory where the JAR file should be
if [[ -d "${CACHE_DIR}/validator-standalone.jar" ]]; then
    echo "[ERROR] ${CACHE_DIR}/validator-standalone.jar is a directory. Remove it (rm -rf compliance/cache) and re-run." >&2
    exit 1
fi

# 1. KoSIT Validator standalone JAR
KOSIT_JAR="${DOWNLOAD_DIR}/validator-${KOSIT_VALIDATOR_VERSION}-standalone.jar"
fetch_and_verify "${KOSIT_VALIDATOR_URL}" "${KOSIT_VALIDATOR_SHA256}" "${KOSIT_JAR}"
cp -f "${KOSIT_JAR}" "${CACHE_DIR}/validator-standalone.jar"

# 2. XRechnung 3.0.2 + EN 16931 configuration
XRECHNUNG_ZIP="${DOWNLOAD_DIR}/xrechnung-${XRECHNUNG_CONFIG_VERSION}.zip"
fetch_and_verify "${XRECHNUNG_CONFIG_URL}" "${XRECHNUNG_CONFIG_SHA256}" "${XRECHNUNG_ZIP}"
extract_bundle "${XRECHNUNG_ZIP}" "${CACHE_DIR}/xrechnung" "${XRECHNUNG_CONFIG_SHA256}"

# 3. Factur-X 1.09.2 / ZUGFeRD 2.5.2 configuration
FACTURX_ZIP="${DOWNLOAD_DIR}/facturx-${FACTURX_CONFIG_VERSION}.zip"
fetch_and_verify "${FACTURX_CONFIG_URL}" "${FACTURX_CONFIG_SHA256}" "${FACTURX_ZIP}"
extract_bundle "${FACTURX_ZIP}" "${CACHE_DIR}/facturx" "${FACTURX_CONFIG_SHA256}"

# 4. Peppol BIS 3.0.21 (enabled once PEPPOL_CONFIG_SHA256 is pinned in versions.lock)
if [[ -n "${PEPPOL_CONFIG_SHA256}" ]]; then
    PEPPOL_ZIP="${DOWNLOAD_DIR}/peppol-${PEPPOL_CONFIG_VERSION}.zip"
    fetch_and_verify "${PEPPOL_CONFIG_URL}" "${PEPPOL_CONFIG_SHA256}" "${PEPPOL_ZIP}"
    extract_bundle "${PEPPOL_ZIP}" "${CACHE_DIR}/peppol" "${PEPPOL_CONFIG_SHA256}"
else
    echo "[skip] Peppol BIS 3.0.21 not yet pinned (set PEPPOL_CONFIG_SHA256 in compliance/versions.lock when ready)."
fi

echo "[done] All pinned compliance assets are ready in compliance/cache/."
