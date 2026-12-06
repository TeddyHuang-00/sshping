CLIFF_OPTS := "--tag-pattern '^v[0-9]+\\.[0-9]+\\.[0-9]+$'"

[doc("Preview the release notes since the last version")]
[group("release")]
changelog:
    git cliff {{ CLIFF_OPTS }} --unreleased

[doc("Bump the version (from commits, or e.g. 0.6.0-rc.1), update CHANGELOG.md, commit, push main")]
[group("release")]
release VERSION="": test
    #!/usr/bin/env bash
    set -euo pipefail
    version="{{ VERSION }}"
    if [ -z "$version" ]; then version=$(git cliff {{ CLIFF_OPTS }} --bumped-version); fi
    version="${version#v}"
    read -rp "Release v$version? [y/N] " yn
    [ "$yn" = "y" ] || { echo "Aborting."; exit 1; }
    sed -i "0,/^version = \".*\"/s//version = \"$version\"/" Cargo.toml
    cargo update --workspace --quiet
    # Prereleases keep their notes under [unreleased] until the stable version.
    case "$version" in
        *-*) ;;
        *) git cliff {{ CLIFF_OPTS }} --tag "v$version" -o CHANGELOG.md; typos CHANGELOG.md ;;
    esac
    cargo publish --dry-run --locked --allow-dirty
    jj commit -m "chore(release): v$version"
    jj bookmark set main -r @-
    jj git push --bookmark main
    echo "Pushed main. Once CI passes, run: just tag"

[doc("Once main's CI has passed, tag it and push the tag (starts the release and publishing)")]
[group("release")]
tag:
    #!/usr/bin/env bash
    set -euo pipefail
    version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
    commit=$(jj log -r main --no-graph -T commit_id)
    ci=$(gh run list --workflow ci.yml --commit "$commit" --json status,conclusion \
        --jq '.[0] | "\(.status) \(.conclusion)"')
    if [ "$ci" != "completed success" ]; then
        echo "CI on main (${commit:0:8}) is '${ci:-not started}', not 'completed success'." >&2
        exit 1
    fi
    jj tag set "v$version" -r main
    jj git push --tag "v$version"
