#!/bin/sh
# What cargo runs a program with on macOS (config.toml beside this file). A test goes from
# target/debug/deps to target/debug/alone, by a hard link; any other program is run as it is.
#
# When a program asks to be told of changes in a folder, macOS first goes through the folder the
# program is in, and does that for one program at a time on the whole machine. deps has tens of
# thousands of files, and the tests ask over a thousand times: each waited for up to a minute, and
# so did every other program that asked, as xmide itself.
program=$1
shift
case ${program%/*} in
*/deps)
    folder=${program%/deps/*}/alone
    alone=$folder/${program##*/}
    # Not again while another run of it begins.
    [ "$program" -ef "$alone" ] || { mkdir -p "$folder" && ln -f "$program" "$alone"; }
    # Never what is left there of an earlier build.
    [ "$program" -ef "$alone" ] && program=$alone
    ;;
esac
exec "$program" "$@"
