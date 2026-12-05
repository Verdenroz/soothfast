#!/usr/bin/env bash
# Touches the trees a pull request job wrote: copies them between the job's overlay and the
# per-pull-request store, measures them and deletes them. prcache.sh runs it in a container with
# no network, a read-only root and only the volumes a step needs, so the host never reads those
# trees, and prints nothing but lines that prcache.sh matches against fixed patterns.
# The caller holds the pull request's lock for seed, harvest and delete, and kills the container
# when it runs past its limit.
# Usage: prcache-helper.sh probe | watch | signal ready|denied | seed REPO PR NAME... |
#        harvest REPO PR MAX_BYTES MAX_FILES MAX_NAMES | delete PR | list | gc MINUTES
# PRCACHE_STORE, PRCACHE_OVERLAY and PRCACHE_REFLINK exist for the offline tests.
set -euo pipefail
shopt -s nullglob

store=${PRCACHE_STORE:-/store}
overlay=${PRCACHE_OVERLAY:-/overlay}
reflink=${PRCACHE_REFLINK:-always}
name_re='^[A-Za-z0-9_][A-Za-z0-9._-]{0,127}$'
pr_re='^[0-9]{1,9}$'
repo_re='^[A-Za-z0-9_][A-Za-z0-9._-]*/[A-Za-z0-9_][A-Za-z0-9._-]*$'

real_dir() { [ -d "$1" ] && [ ! -L "$1" ]; }

# The job wrote the source, so symlinks are copied as links and never followed, hard links are not
# kept, and timestamps are (cargo compares them).
copy() {
  cp -r --no-dereference --preserve=mode,timestamps --reflink="$reflink" "$1/." "$2"
}

# generation REPO NAME: the directory the job's current generation points to, or fail.
generation() {
  local dir=$overlay/$1/$2 target
  real_dir "$overlay/${1%%/*}" && real_dir "$overlay/$1" && real_dir "$dir" || return 1
  target=$(readlink "$dir/current") || return 1
  [[ $target =~ ^[0-9]+$ ]] || return 1
  real_dir "$dir/$target" || return 1
  echo "$dir/$target"
}

# walk DIR MAX_FILES MAX_BYTES: prints "files bytes ok|over|special", counting every link's size and
# stopping at the first limit so a huge tree is never walked in full.
walk() {
  { find -P "$1" -printf '%y %s\n' || true; } | awk -v max_files="$2" -v max_bytes="$3" '
    { files++; if ($1 == "f") bytes += $2; else if ($1 != "d" && $1 != "l") special = 1
      if (files > max_files || bytes > max_bytes || special) { over = 1; exit } }
    END { printf "%.0f %.0f %s\n", files, bytes, (special ? "special" : over ? "over" : "ok") }'
}

# clean DIR: removes a tree the job may have made read-only.
clean() {
  real_dir "$1" || return 0
  chmod -R u+rwX "$1"
  rm -rf "$1"
}

cmd=${1:?command}
shift
case $cmd in
  probe)
    file=$(mktemp "$store/.probe.XXXXXX")
    there=$(mktemp "$overlay/.probe.XXXXXX")
    back=$(mktemp "$store/.probe.XXXXXX")
    trap 'rm -f "$file" "$there" "$back"' EXIT
    head -c 1048576 /dev/urandom >"$file"
    cp --reflink="$reflink" "$file" "$there"
    cp --reflink="$reflink" "$there" "$back"
    echo ok
    ;;
  watch)
    handoff=$overlay/.handoff
    while :; do
      if real_dir "$handoff"; then
        for file in "$handoff"/request.*; do
          base=${file##*/}
          if [[ $base =~ ^request\.[0-9]{1,20}$ ]] && [ -f "$file" ] && [ ! -L "$file" ]; then
            echo "$base"
            exit 0
          fi
        done
      fi
      sleep 1
    done
    ;;
  signal)
    [[ $1 =~ ^(ready|denied)$ ]]
    real_dir "$overlay/.handoff"
    rm -f "$overlay/.handoff/$1"
    : >"$overlay/.handoff/$1"
    ;;
  seed)
    repo=$1 pr=$2
    shift 2
    [[ $repo =~ $repo_re && $pr =~ $pr_re ]]
    for name in "$@"; do
      [[ $name =~ $name_re && $name != registry ]]
      source=$store/data/$pr/$name
      { real_dir "$store/data" && real_dir "$store/data/$pr" && real_dir "$source"; } || continue
      mkdir -p "$overlay/$repo"
      real_dir "$overlay/${repo%%/*}" && real_dir "$overlay/$repo" || exit 1
      gen=$(date +%s%N)
      mkdir -p "$overlay/$repo/$name/$gen"
      copy "$source" "$overlay/$repo/$name/$gen"
      ln -sfn "$gen" "$overlay/$repo/$name/current"
      echo "seeded $name"
    done
    ;;
  harvest)
    repo=$1 pr=$2 max_bytes=$3 max_files=$4 max_names=$5
    [[ $repo =~ $repo_re && $pr =~ $pr_re && $max_bytes =~ ^[0-9]+$ && $max_files =~ ^[0-9]+$ && $max_names =~ ^[0-9]+$ ]]
    mkdir -p "$store/data" "$store/tmp"
    for leftover in "$store/tmp/$pr".*; do clean "$leftover"; done
    stage=$(mktemp -d "$store/tmp/$pr.new.XXXXXX")
    trap 'clean "$stage"' EXIT
    names=0 total=0
    report=()
    if real_dir "$overlay/${repo%%/*}" && real_dir "$overlay/$repo"; then
      for dir in "$overlay/$repo"/*; do
        name=${dir##*/}
        [[ $name =~ $name_re && $name != registry ]] || continue
        gen=$(generation "$repo" "$name") || continue
        read -r files bytes verdict < <(walk "$gen" "$max_files" "$((max_bytes - total))")
        [ "$verdict" != special ] || continue
        names=$((names + 1))
        [ "$names" -le "$max_names" ] || break
        if [ "$verdict" = over ]; then
          echo rejected
          exit 0
        fi
        total=$((total + bytes))
        mkdir "$stage/$name"
        copy "$gen" "$stage/$name"
        report+=("saved $name $bytes $files")
      done
    fi
    if real_dir "$store/data/$pr"; then
      mv "$store/data/$pr" "$stage.old"
    fi
    mv "$stage" "$store/data/$pr"
    clean "$stage.old"
    [ "${#report[@]}" -eq 0 ] || printf '%s\n' "${report[@]}"
    echo 'done'
    ;;
  delete)
    [[ $1 =~ $pr_re ]]
    real_dir "$store/data" || exit 0
    clean "$store/data/$1"
    ;;
  list)
    for pr_dir in "$store"/data/*; do
      pr=${pr_dir##*/}
      { real_dir "$pr_dir" && [[ $pr =~ $pr_re ]]; } || continue
      echo "pr $pr"
      for dir in "$pr_dir"/*; do
        name=${dir##*/}
        if real_dir "$dir" && [[ $name =~ $name_re ]]; then echo "name $pr $name"; fi
      done
    done
    ;;
  gc)
    [[ $1 =~ ^[0-9]+$ ]]
    for entry in "$store"/tmp/*; do
      [ -z "$(find "$entry" -maxdepth 0 -mmin "+$1" -print -quit)" ] || clean "$entry"
    done
    ;;
  *)
    echo "unknown command $cmd" >&2
    exit 2
    ;;
esac
