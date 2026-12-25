#!/usr/bin/env bash
# Downloads the photo-reading models for developers and CI, and checks each
# file against its known checksum. The folder is laid out as an installation
# keeps them, for CORG_PHOTO_MODELS. (An installation gets its own from its
# Owner, in setup or settings.)
# Usage: scripts/download-photo-models.sh FOLDER [small|medium]
set -euo pipefail

folder=${1:?Usage: scripts/download-photo-models.sh FOLDER [small|medium]}
size=${2:-small}

# Each line: the name Corg keeps it under, the model, the file, the revision of
# huggingface.co/PaddlePaddle/PP-OCRv6_<size>_<det|rec>_onnx, and its SHA-256.
case $size in
  small) files='
detection det inference.onnx 28fe5895c24fd108c19eb3e8479f4ab385fbfc62 d73e0058b7a8086bbd57f3d10b8bcd4ff95363f67e06e2762b5e814fe9c9410e
detection det inference.yml 28fe5895c24fd108c19eb3e8479f4ab385fbfc62 193f435274bf9f0b5f71a929bbfbcf148282df7e633b34e7c373e8f44741b516
recognition rec inference.onnx b8f84f0b80c529de40b4fbb3544b84fa7233a513 5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634
recognition rec inference.yml b8f84f0b80c529de40b4fbb3544b84fa7233a513 ab078671bb49f06228eadccd34f1bb501e157f7a047095ffb943ba81512c77d1' ;;
  medium) files='
detection det inference.onnx 61323801669c338b7891481ec7bac61ce31b576a eb13b44b25bb36f89528b68720af8a61d9cf381176107f465db1757b65d086e1
detection det inference.yml 61323801669c338b7891481ec7bac61ce31b576a 7298d5ead546584af2504d03355f881ac7a7bc0eb1e282d3e159277c1d0af871
recognition rec inference.onnx 50c7eacafc52fa7bcf4194e8cd08e46f8558504b 9c09abf0957f7968c7586464b7397b84ad2387a0497a351af40e9acc71b673ba
recognition rec inference.yml 50c7eacafc52fa7bcf4194e8cd08e46f8558504b 991b700facf5b50a7de193468207d5f4255b538dde0d312ae3b7c7a9b6873129' ;;
  *) echo "The models are small or medium, not $size" >&2; exit 1 ;;
esac

while read -r part model file revision checksum; do
  [[ -n $part ]] || continue
  mkdir -p "$folder"
  target=$folder/$part.${file##*.}
  if ! echo "$checksum  $target" | sha256sum --check --status 2>/dev/null; then
    curl --silent --show-error --fail --location --retry 3 --output "$target.part" \
      "https://huggingface.co/PaddlePaddle/PP-OCRv6_${size}_${model}_onnx/resolve/$revision/$file"
    if ! echo "$checksum  $target.part" | sha256sum --check --status; then
      rm -f "$target.part"
      echo "$target does not match its checksum, so it was not kept" >&2
      exit 1
    fi
    mv "$target.part" "$target"
  fi
done <<<"$files"

echo "The $size models are in $folder."
