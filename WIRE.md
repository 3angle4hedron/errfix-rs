# Wire format v1

Request on stdin, response on stdout. Every request line ends in LF (the last line too).

    EF1 SIG
    SRC <hex-source>
    SEV <error|warning>
    LOGGER <hex-logger>       may be empty (an empty line tail after "LOGGER ")
    MSG <hex-message>         may be empty

Hex is lowercase `[0-9a-f]` pairs; decoded bytes must be UTF-8. Nothing may follow the last line.
The request decides one error entry:

    signature = <source>:<severity>:<normalize_message(logger ": " message)>   (or message alone if logger empty)
    id        = "e" + 12 lowercase hex of fnv1a64(signature) & 0xffffffffffff
    repo      = owning_repo(source, signature)

`normalize_message` splits on Unicode whitespace, rewrites each token:

    uuid (8-4-4-4-12 hex with dashes, outer non-alnum trimmed) -> <uuid>
    local-<8+ hex/dash chars>                                  -> local-<id>
    8+ ASCII alphanumeric chars, all hex, with a digit and a letter -> <hex>
    each run of ASCII digits                                   -> <n>

then joins with single spaces and truncates to 200 chars (appending `…` when cut).

`owning_repo` reads the logger from the signature (`logger: ` before the first `: ` after the
third field), checks `hermes_plugins.<category>__<name>` and `plugin/<name>`, then the source
(`stack-sync` -> lobotomy-stack, `doctor` -> hermes-powerkit, `android`/`desktop-log`/`config` ->
Hermes-Agent-Rs), then the gateway logger roots, then the hyphen-run name table; anything else is
`Lobotomy-Labs/Hermes-Agent-Rs`. Message text never decides the repo.

Response, one line + LF:

    OK <hex-signature> <hex-id> <hex-repo>
    ERR <code>            bad_header | bad_src | bad_sev | bad_logger | bad_msg | bad_hex |
                          bad_utf8 | short_body | trailing_data | too_large

Input above 1 MiB gets `ERR too_large`. A malformed request never yields `OK`; callers must treat
anything but `OK` as a failed decision and fall back to the Rust twin.
