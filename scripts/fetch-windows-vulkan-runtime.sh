#!/usr/bin/env bash
# Stage the official x64 Vulkan loader and its redistribution notices.
set -euo pipefail

if [[ $# -ne 1 || -z $1 ]]; then
  echo "Usage: $0 OUTPUT_DIRECTORY" >&2
  exit 2
fi

version=1.4.370.0
archive="VulkanRT-X64-${version}-Components"
# LunarG's published digest: https://vulkan.lunarg.com/sdk/files.json
sha256=c6da9e9a9cd77302e93fa4d1c5e1bbe7587abad80108d5dbebebe0d9ee9dd82f
work_dir=$(mktemp -d)
trap 'rm -rf "$work_dir"' EXIT

curl --fail --location --silent --show-error --retry 3 \
  "https://sdk.lunarg.com/sdk/download/${version}/windows/${archive}.zip" \
  --output "$work_dir/runtime.zip"
printf '%s  %s\n' "$sha256" "$work_dir/runtime.zip" | sha256sum --check --status
unzip -p "$work_dir/runtime.zip" "$archive/x64/vulkan-1.dll" > "$work_dir/vulkan-1.dll"
unzip -p "$work_dir/runtime.zip" "$archive/VulkanRT-License.txt" > "$work_dir/VulkanRT-License.txt"
test -s "$work_dir/vulkan-1.dll"
test -s "$work_dir/VulkanRT-License.txt"
mkdir -p -- "$1"
install -m 644 "$work_dir/vulkan-1.dll" "$work_dir/VulkanRT-License.txt" "$1/"
