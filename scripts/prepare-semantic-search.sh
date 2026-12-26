#!/usr/bin/env bash
# Prepare M6.1 model artifacts and a private worker credential. No services start here.
set -euo pipefail
umask 077

if [[ ${EUID} -ne 0 ]]; then
  printf 'Run this script with sudo on the Linux Docker host.\n' >&2
  exit 1
fi

for tool in curl sha256sum openssl install mktemp mv ln chown chmod wc rm; do
  command -v "$tool" >/dev/null || { printf 'Missing required command: %s\n' "$tool" >&2; exit 1; }
done

model_dir=${ARCDOS_AI_MODEL_DIR:-/srv/arcdos/models/minilm}
model_root=$model_dir
token_path=${ARCDOS_AI_TOKEN_PATH:-/etc/arcdos/ai-token}
if [[ $model_dir != /* || $model_dir == / || $token_path != /* || $token_path == / ]]; then
  printf 'Model and credential paths must be absolute, non-root paths.\n' >&2
  exit 1
fi

model_base=https://huggingface.co/sentence-transformers/all-MiniLM-L6-v2/resolve/1110a243fdf4706b3f48f1d95db1a4f5529b4d41
model_hash=6fd5d72fe4589f189f8ebc006442dbb529bb7ce38f8082112682524616046452
tokenizer_hash=be50c3628f2bf5bb5e3a7f17b1f74611b2561a3a27eeab05e5aa30f411572037
temporary=
trap 'if [[ -n $temporary ]]; then rm -f -- "$temporary"; fi' EXIT

install -d -o 10001 -g 10001 -m 0750 -- "$model_dir" "$model_dir/onnx"

prepare_artifact() {
  local relative=$1 expected=$2 destination
  destination=$model_dir/$relative
  if [[ -f $destination ]] && printf '%s  %s\n' "$expected" "$destination" | sha256sum --check --status; then
    printf 'Verified existing %s\n' "$relative"
  else
    temporary=$(mktemp "${destination%/*}/.arcdos-download.XXXXXX")
    curl --fail --location --proto '=https' --proto-redir '=https' \
      --connect-timeout 10 --max-time 300 --retry 3 \
      --output "$temporary" "$model_base/$relative"
    if ! printf '%s  %s\n' "$expected" "$temporary" | sha256sum --check --status; then
      printf 'Checksum mismatch for %s; existing artifact was not replaced.\n' "$relative" >&2
      exit 1
    fi
    chown 10001:10001 -- "$temporary"
    chmod 0440 -- "$temporary"
    mv -f -- "$temporary" "$destination"
    temporary=
    printf 'Downloaded and verified %s\n' "$relative"
  fi
  chown 10001:10001 -- "$destination"
  chmod 0440 -- "$destination"
}

prepare_artifact onnx/model.onnx "$model_hash"
prepare_artifact tokenizer.json "$tokenizer_hash"

if [[ ${ARCDOS_AI_IMAGE_SEARCH:-false} == true || ${ARCDOS_AI_FACE_MATCHING:-true} == true ]]; then
  model_dir=$model_root/clip
  model_base=https://huggingface.co/Xenova/clip-vit-base-patch32/resolve/07f731b0c5a8788359c7d34d35f248f341159dbb
  install -d -o 10001 -g 10001 -m 0750 -- "$model_dir" "$model_dir/onnx"
  prepare_artifact onnx/vision_model_quantized.onnx 583fd1110a514667812fee7d684952aaf82a99b959760c8d7dca7e0ab9839299
  if [[ ${ARCDOS_AI_IMAGE_SEARCH:-false} == true ]]; then
    prepare_artifact onnx/text_model_quantized.onnx 73baab855d406190da9faa498cfedf65f15cf309f4cc7385b7b032e6d08e5c3a
    prepare_artifact tokenizer.json f7f3b7af117d467b58374797691a6438d3e6b9e9cef800dfd5dced7f697a90cd
  fi
fi

if [[ ${ARCDOS_AI_IMAGE_CAPTIONS:-false} == true ]]; then
  model_dir=$model_root/florence
  model_base=https://huggingface.co/onnx-community/Florence-2-base-ft/resolve/c08885ed6e828ef96fa098377b8e028a166e6c4f
  install -d -o 10001 -g 10001 -m 0750 -- "$model_dir" "$model_dir/onnx"
  prepare_artifact tokenizer.json d69dcdb2323e124ac4f800cb9863ddccea0d7bb11e16125e8df3bd60f2f8aeac
  prepare_artifact onnx/vision_encoder_quantized.onnx 3b79d54f23f666f731549db23cb070c35a979ce19cbd9720e90e67a78dc9768c
  prepare_artifact onnx/embed_tokens_quantized.onnx 6b2258db1c8ee9b160576ccde3cd3814d83a2edaed0dd1c6ca9ff3c38fa62214
  prepare_artifact onnx/encoder_model_quantized.onnx f4ad7a68f1fb875d3bcf735ea14a7021b7ba7e83baf7cf10289881b4ed6d9b85
  prepare_artifact onnx/decoder_model_merged_quantized.onnx f22f52f980c33df0efa15932c2f3db6d9d3595ce6387eca938b8cfe23dc4c641
fi

if [[ ${ARCDOS_AI_FACE_MATCHING:-true} == true ]]; then
  model_dir=$model_root/faces
  zoo=https://media.githubusercontent.com/media/opencv/opencv_zoo/48b10fa505aeb51fbd127fc60a5c660040e823b7/models
  install -d -o 10001 -g 10001 -m 0750 -- "$model_dir"
  model_base=$zoo/face_detection_yunet
  prepare_artifact face_detection_yunet_2023mar.onnx 8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4
  model_base=$zoo/face_recognition_sface
  prepare_artifact face_recognition_sface_2021dec.onnx 0ba9fbfa01b5270c96627c4ef784da859931e02f04419c829e83484087c34e79
  model_base=https://huggingface.co/opencv/object_detection_nanodet/resolve/81a2a35b00f92e9bd03f03d9b611076d9aa2f942
  prepare_artifact object_detection_nanodet_2022nov.onnx 4b82da9944b88577175ee23a459dce2e26e6e4be573def65b1055dc2d9720186
fi

if [[ -e $token_path || -L $token_path ]]; then
  if [[ ! -f $token_path || -L $token_path ]]; then
    printf 'Existing worker credential must be a regular file, not a symlink.\n' >&2
    exit 1
  fi
  # Match the worker's bounded URL-safe credential format without printing it.
  if [[ $(wc -c < "$token_path") -gt 258 ]]; then
    printf 'Existing worker credential is too large; it was not changed.\n' >&2
    exit 1
  fi
  existing=$(<"$token_path")
  existing=${existing%$'\r'}
  if [[ ! $existing =~ ^[A-Za-z0-9_-]{32,256}$ ]]; then
    printf 'Existing worker credential is invalid; it was not changed.\n' >&2
    exit 1
  fi
  unset existing
  printf 'Keeping the existing worker credential.\n'
else
  install -d -m 0755 -- "${token_path%/*}"
  temporary=$(mktemp "${token_path%/*}/.arcdos-ai-token.XXXXXX")
  openssl rand -hex 32 > "$temporary"
  chown 10001:10001 -- "$temporary"
  chmod 0400 -- "$temporary"
  # Link atomically without overwriting a credential another process created.
  ln -- "$temporary" "$token_path"
  rm -f -- "$temporary"
  temporary=
  printf 'Created a private worker credential.\n'
fi
chown 10001:10001 -- "$token_path"
chmod 0400 -- "$token_path"

printf '\nSemantic-search artifacts are ready. No containers were started.\n'
printf 'Keep deploy/compose.ai.yml in the Compose command when enabling the worker.\n'
