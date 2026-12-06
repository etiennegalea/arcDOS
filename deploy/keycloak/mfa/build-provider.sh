#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 2 || ! -d "$1" ]]; then
    echo "Usage: bash build-provider.sh KEYCLOAK_LIB_MAIN OUTPUT_JAR" >&2
    exit 2
fi

lib=$(cd "$1" && pwd)
source_dir=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

if [[ ! -f "$lib/org.keycloak.keycloak-services-26.8.2.jar" ]]; then
    echo "This provider is pinned to Keycloak 26.8.2" >&2
    exit 2
fi

"${JAVA_HOME:+$JAVA_HOME/bin/}javac" --release 21 -proc:none -Xlint:all -Werror \
    -classpath "$lib/*" -d "$work" "$source_dir"/src/io/arcdos/keycloak/*.java
"${JAVA_HOME:+$JAVA_HOME/bin/}jar" --create --file "$2" -C "$work" . -C "$source_dir/resources" .
