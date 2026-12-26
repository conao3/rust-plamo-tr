# Stage 2 independent review

Auditor commit `95c615a3b0114b01ecd534774f8989d5b0753a7e`

Survived: 3 / Disproved: 4 / Vetoed: 1

## S1 (vetoed) - Keep the silent timeout victim

`src/api.rs:570,664,857,895`

Reply::send advertises an extra byte and holds the socket open for 60 x 50 ms. Both stalled_stream_is_reported_as_a_timeout and interrupted_token_response_is_a_transport_error require the 500 ms client deadline to fire before EOF. The joined worker is the timeout victim even though it is a thread. A shorter hold can turn timeout into truncation. Peer closure depends on client cleanup and gives no deterministic saving. Preserve the sleep, joins, keepalive cadence and accept polling.

## S2 (survived) - Four request counts are fixed by construction

`src/api.rs:597-639,716-717,759,817,857`

Mock::start accepts once and pushes once per script slot, even for None. A missing request panics at the accept deadline and requests() propagates that panic via join().unwrap(). The retry, excessive Retry-After, redirect and translate_with scripts therefore return exactly 4, 2, 1 and 2 entries on every successful join. Extra attempts after the final slot cannot enter the vector. Only the length comparisons are redundant. Keep all joins, payload, status and error checks. No retry defect was demonstrated and adding a counter is outside this finding.

## S3 (survived) - The missing terminator test discards its evidence

`src/api.rs:477-482`

The valid event with completed=false decodes as index 0 and Hello. read_stream invokes the callback before returning the EOF ServiceError. Rejecting this event immediately would also pass is_err() and leave collected empty. The neighboring success test uses completed=true and [DONE]. Check the delivered chunk and the specific stream ended before [DONE] error. Keep the separate empty stream case. This is a test gap only.

## S4 (disproved) - Equivalent test setup is a style choice

`src/main.rs:432-456`

Both the inline destructure and translation_args call parse through rewrite_help and reject a different command. The helper is used by the stdin and HTML tests. Substitution leaves the literal help assertion and all failure paths intact. No dead path, coverage gain or measured saving.

## S5 (disproved) - The serializer is live

`src/main.rs:138-142`

translate_text passes both optional codes to json! for debug diagnostics. Some serializes the canonical string and None produces null. Deriving Serialize would use the newtype serializer instead of serialize_str, with equivalent ordinary JSON. The integration test checks diagnostic privacy, not the exact encoding. The private wrapper also carries the clap parser result. No demonstrated defect or speedup.

## S6 (disproved) - The JSON formatter has a live caller

`src/output.rs:14,28-30`

main.rs declares output privately and write_output calls render. Its default Json arm calls json to pretty-print and enforce the Value invariant. Both the control-character round trip and binary language list exercise this route. The function is absent from lib.rs exports, but inlining a live one-line helper is cosmetic.

## S7 (survived) - Explicit ja or en makes detection unnecessary when source is absent

`src/lang.rs:107-120`

resolve computes detect(text) and evaluates a default that Some(target) discards. The pivot guard then selects None for source regardless of detection, bypassing pair checks. This matches README.md line 116. translate_text uses that Direction for both output and Options, and TranslateRequest omits the absent source. Skip only this unused call. Preserve public detect and resolve, default selection for omitted targets, local detection for other targets and all explicit-source validation. Existing tests cover defaults and non-pivot detection. Check both explicit pivots with undetectable and same-language input.

## S8 (disproved) - The comma shortcut changes observable failures

`src/api.rs:407-418`

Repeated deserialization is real, but consider a line of data: bad, followed by a blank line. Today the first line immediately returns invalid event. Deferring comma-ended fields returns incomplete event at the blank line, or a transport timeout if the peer stalls instead. That can change CLI exit 254 to 255. translate_stream exposes failure timing and partial callbacks, and translate_batch uses the same path. The TRANSLATION fixture also requires adjacent complete events without separators. The synthetic gain does not establish a compatible fix or typical fragmentation.

## Verification and limits

Compared the pinned tree with 748430bdf9d9de6ee502f41bca1dcba9dffb471a. Only Stage 1 reports differ. Reviewed all six audit files and traced the library exports, CLI, tests and README. Preserve every symbol in api-surface.before.txt, including the callback contract and ServiceError classification.

Modeled resolve decisions in Python over 195112 combinations of source, target and detector result (55 listed codes, absence, JA and other on each axis). Suppressing detection only for absent source and explicit ja/en changed no modeled outcome. This checks branch logic independently of whatlang.

Recomputed all 12 paired ratios per workload from 10wh.md. Language median 18.85x, third smallest 18.43x, 11 of 12 above 1.5x. Stream median 156.75x, third smallest 146.54x. Fixed order and synthetic inputs limit both estimates. S7 stands on unused work alone. Neither ratio measures end-to-end translation.

The ten recorded warm runs have median 3.274 s. Cargo and Nix were unavailable for fresh runs. The local cold versus warm compilation gap does not establish CI savings. Both workflow action tags match actions.lock. Keep both Nix checks and leave CI unchanged.
