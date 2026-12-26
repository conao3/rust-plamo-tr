# Stage 1 audit

Full review of src/api.rs, src/lang.rs, src/lib.rs, src/main.rs, src/output.rs, tests/cli.rs at 748430bdf9d9de6ee502f41bca1dcba9dffb471a. All 44 tests passed in each of ten warm runs. Median wall time was 3.274 s (3.188 to 3.431 s). No observed flakes. Findings require independent verification before edits.

## S1 - fixed sleep (src/api.rs:570,664,857,895)

The stalled mock thread sleeps for 60 x 50 ms. Joining it holds each stalled test open for 3 s despite the 500 ms client deadline. The two tests can overlap. Check a bounded wait for peer closure while preserving a silent socket. This thread is joined normally.

## S2 - redundant assertions (src/api.rs:597-639,716-717,759,817,857)

The mock pushes exactly one request per scripted reply or panics before join succeeds. Four length assertions repeat the script size and cannot detect additional attempts after the listener exits. Keep the joins and payload checks. Use an independent attempt counter to verify retry limits.

## S3 - unused test result (src/api.rs:477-482)

stream_without_done_is_an_error accumulates Hello but never checks it. An immediate parse failure also passes. Verify the callback payload and the missing terminator error.

## S4 - duplicated test logic (src/main.rs:432-456)

help_as_a_parameter_value_is_kept parses and extracts TranslateTextArgs again. The translation_args helper already does both operations.

## S5 - redundant wrapper (src/main.rs:138-142)

LanguageCode serializes its sole string field manually. A derived Serialize on this newtype has the same JSON representation. Check debug output for both present and absent codes.

## S6 - redundant wrapper (src/output.rs:14,28-30)

json has a single caller in the private output module and wraps only pretty serialization and its invariant check. The Json match arm can express both directly.

## S7 - unused computation (src/lang.rs:107-120)

With no source and explicit ja or en target, detect scans the text even though resolve returns source None and the specified target. Preserve detection for omitted and non-pivot targets. See 10wh.md.

## S8 - repeated parsing (src/api.rs:407-418)

Each split data field triggers deserialization of the entire accumulated prefix. A long results array split after each comma repeatedly constructs and drops earlier chunks. See 10wh.md.

No wholly vacuous test, code-restating comment, dead legacy path or confirmed incorrect translation result identified. Keep the periodic keepalive writes, bounded accept polling and production retry backoff. No victim child sleep flagged.
