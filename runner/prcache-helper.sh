#!/usr/bin/env bash
# Touches the trees a pull request job wrote: copies them between the job's overlay and the
# per-pull-request store, measures them and deletes them. prcache.sh runs it in a container with
# no network, a read-only root and only the volumes a step needs, so the host never reads those
# trees, and prints nothing but lines that prcache.sh matches against fixed patterns.
# Usage: prcache-helper.sh probe | watch | signal ready|denied | seed REPO PR NAME... |
#        harvest REPO PR MAX_BYTES MAX_FILES MAX_NAMES | delete PR | list | gc
# PRCACHE_STORE, PRCACHE_OVERLAY and PRCACHE_REFLINK exist for the offline tests.
set -euo pipefail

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
    file=$store/.probe.$$
    head -c 1048576 /dev/urandom >"$file"
    trap 'rm -f "$file" "$overlay/.probe.$$" "$store/.probe-back.$$"' EXIT
    cp --reflink=always "$file" "$overlay/.probe.$$"
    cp --reflink=always "$overlay/.probe.$$" "$store/.probe-back.$$"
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
    stage=$store/tmp/$pr.new.$$
    mkdir "$stage"
    names=0 total=0
    report=()
    if real_dir "$overlay/${repo%%/*}" && real_dir "$overlay/$repo"; then
      for dir in "$overlay/$repo"/*; do
        name=${dir##*/}
        [[ $name =~ $name_re && $name != registry ]] || continue
        gen=$(generation "$repo" "$name") || continue
        [ -z "$(find -P "$gen" ! -type f ! -type d ! -type l -print -quit)" ] || continue
        names=$((names + 1))
        [ "$names" -le "$max_names" ] || break
        files=$(find -P "$gen" | head -n "$((max_files + 1))" | wc -l)
        bytes=$(du -sb "$gen" | cut -f1)
        if [ "$files" -gt "$max_files" ] || [ "$bytes" -gt "$max_bytes" ] || [ "$((total + bytes))" -gt "$max_bytes" ]; then
          clean "$stage"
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
      mv "$store/data/$pr" "$store/tmp/$pr.old.$$"
    fi
    mv "$stage" "$store/data/$pr"
    clean "$store/tmp/$pr.old.$$"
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
      if ! { real_dir "$pr_dir" && [[ $pr =~ $pr_re ]]; }; then
        echo "junk $pr"
        continue
      fi
      echo "pr $pr"
      for dir in "$pr_dir"/*; do
        name=${dir##*/}
        real_dir "$dir" && [[ $name =~ $name_re ]] && echo "name $pr $name" || echo "junk $pr/$name"
      done
    done
    ;;
  gc)
    for entry in "$store"/tmp/*; do
      [ -z "$(find "$entry" -maxdepth 0 -mmin +1440 -print -quit)" ] || clean "$entry"
    done
    ;;
  *)
    echo "unknown command $cmd" >&2
    exit 2
    ;;
esac
