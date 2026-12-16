#!/bin/bash
# Hermes addresses the desktop CLI by this name. LiteCUA serves every verb.
export DO_NOT_TRACK=1
exec "${HERMES_LITE_ENGINE:?Missing Lite desktop engine}" --gateway "$@"
