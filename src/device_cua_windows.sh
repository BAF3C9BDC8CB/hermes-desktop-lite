#!/bin/bash
# Hermes keeps its heartbeat and log on disk. Only the driver's IPC argument
# needs the Win32 pipe namespace; every command for the session shares it.
export DO_NOT_TRACK=1
args=("$@")
# @pointer-mode@
pipe_prefix='\\.\pipe\hermes-lite-@bundle-id@-hcua-'
if [[ $shared_pointer != 0 ]]; then
    pipe_prefix='\\.\pipe\hermes-lite-@bundle-id@-shared-hcua-'
    if [[ $shared_pointer == 2 ]]; then
        # A daemon keeps its input policy for its lifetime, including across reconnects.
        export HERMES_LITE_SHARED_POINTER=1
    fi
    [[ $1 == serve ]] && args+=(--no-overlay)
elif [[ $1 == serve && $HERMES_LITE_CURSOR_THEME == io.hermeslite.cursor.aurora ]]; then
    args+=(--cursor-theme "$HERMES_LITE_CURSOR_THEME")
fi
for ((i=0; i+1<$#; i++)); do
    if [[ ${args[i]} == --socket && ${args[i+1]} =~ /hcua-([[:xdigit:]]{10}|[[:xdigit:]]{32})\.sock$ ]]; then
        args[i+1]="$pipe_prefix${BASH_REMATCH[1]}"
        if [[ $1 == serve && -n ${HERMES_LITE_CUA_OWNER:-} && -x $HERMES_LITE_CUA_HELPER ]]; then
            exec "$HERMES_LITE_CUA_HELPER" --device-cua-serve "${args[@]}"
        fi
        break
    fi
done
result=
if [[ $1 == call && ( $2 == get_window_state || $2 == get_desktop_state || $2 == screenshot ) ]]; then
    if [[ $2 == get_window_state || $3 =~ \"screenshot_out_file\"[[:space:]]*:[[:space:]]*\"/[a-zA-Z]/ ]]; then
        args[2]=$(printf '%s' "$3" | "$HERMES_LITE_CUA_HELPER" --device-screenshot-args "$2") || exit $?
        set -- "$1" "$2" "${args[2]}" "${@:4}"
    fi
fi
# Keep the driver's command line and JSON envelope unchanged for the gateway.
if [[ $1 == call && -n ${LITE_CONTROL_BIN:-} ]]; then
    case $2 in
        get_window_state|get_desktop_state|screenshot|click|right_click|middle_click|double_click|drag|scroll|type_text|press_key|hotkey|set_value|bring_to_front|focus_app|activate_app|move_cursor)
            if ! result=$(printf '%s' "$3" | "$LITE_CONTROL_BIN" --lite-gate "$2"); then
                if [[ $result == *'"isError":true'* ]]; then
                    printf '%s\n' "$result"
                else
                    printf '%s\n' '{"isError":true,"code":"work_screen_unavailable","message":"Lite work screen unavailable. Check the Windows Desktop Runtime and recapture."}'
                fi
                exit 1
            fi
            ;;
    esac
fi
if [[ $1 == call && $2 == double_click && $3 == *'"button"'* ]]; then
    # Hermes also supplies click's default button to double_click, whose
    # Windows schema already implies left. Preserve the target and other args.
    args[2]=$(printf '%s' "$3" | "$HERMES_LITE_CUA_HELPER" --device-double-click-args) || exit $?
fi
if [[ $1 == call && ( $2 == get_window_state || $2 == get_desktop_state ) ]]; then
    if [[ $result == work-screen && $2 == get_desktop_state ]]; then
        set -o pipefail
        printf '%s' "$3" | "$LITE_CONTROL_BIN" --lite-screen | "$HERMES_LITE_CUA_HELPER" --device-screenshot-result "$3"
        exit $?
    fi
    # The driver canonicalizes the PNG name to \\?\C:\...; Hermes subsequently
    # reads that file with Bash utilities. Convert only that JSON string.
    if [[ $result == reframe && -x $HERMES_LITE_CUA_HELPER ]]; then
        set -o pipefail
        "$HERMES_LITE_CUA_EXECUTABLE" "${args[@]}" | "$LITE_CONTROL_BIN" --lite-frame "$3" | "$HERMES_LITE_CUA_HELPER" --device-screenshot-result "$3"
        exit $?
    fi
    if [[ -x $HERMES_LITE_CUA_HELPER ]]; then
        "$HERMES_LITE_CUA_EXECUTABLE" "${args[@]}" | "$HERMES_LITE_CUA_HELPER" --device-screenshot-result "$3"
        codes=("${PIPESTATUS[@]}")
        (( codes[0] != 0 )) && exit "${codes[0]}"
        exit "${codes[1]}"
    fi
    "$HERMES_LITE_CUA_EXECUTABLE" "${args[@]}" | awk '{
        if (match($0, /"screenshot_file_path"[[:space:]]*:[[:space:]]*"/)) {
            begin = RSTART + RLENGTH
            rest = substr($0, begin)
            endquote = index(rest, "\"")
            if (endquote) {
                path = substr(rest, 1, endquote - 1)
                gsub(/\\\\/, "/", path)
                if (substr(path,1,8) == "//?/UNC/") path = "//" substr(path,9)
                else if (substr(path,1,4) == "//?/") path = substr(path,5)
                $0 = substr($0,1,begin-1) path substr(rest,endquote)
            }
        }
        print
    }'
    exit "${PIPESTATUS[0]}"
fi
exec "$HERMES_LITE_CUA_EXECUTABLE" "${args[@]}"
