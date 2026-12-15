#!/bin/bash
# Hermes addresses the desktop CLI by this name. All verbs run in Lite.
export DO_NOT_TRACK=1
args=("$@")
# The same adapter file can serve connections with different preferences.
prefix='hermes-lite-@bundle-id@-hcua-'
if [[ ${LITE_GATEWAY_SHARED_POINTER:-0} == 1 ]]; then
    prefix='hermes-lite-@bundle-id@-shared-hcua-'
fi
for ((i=0; i+1<$#; i++)); do
    if [[ ${args[i]} == --socket ]]; then
        if [[ ${args[i+1]} =~ /hcua-([[:xdigit:]]{10}|[[:xdigit:]]{32})\.sock$ || ${args[i+1]} =~ ^//\./pipe/hcua-([[:xdigit:]]{32})$ ]]; then
            args[i+1]="$prefix${BASH_REMATCH[1]}"
        fi
        break
    fi
done
export DOTNET_DISABLE_GUI_ERRORS=1
engine=${HERMES_LITE_ENGINE:?Missing Lite desktop engine}
if [[ $1 == call && ( $2 == get_window_state || $2 == get_desktop_state ) ]]; then
    set -o pipefail
    args[2]=$(printf '%s' "$3" | "$HERMES_LITE_HELPER" --device-screenshot-args "$2") || exit $?
    "$engine" --gateway "${args[@]}" | "$HERMES_LITE_HELPER" --device-screenshot-result "${args[2]}"
    exit $?
fi
exec "$engine" --gateway "${args[@]}"
