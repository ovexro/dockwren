#!/usr/bin/env python3
"""List every Docker image pinned in apps/*/compose.yaml next to the newest tag of the same shape.

Read-only and advisory (always exits 0 unless a registry cannot be read for ALL images). Run it before a release
(BACKLOG.md ## Open, "Security recheck") and at wrap-up.

  scripts/image-updates.py            all templates
  scripts/image-updates.py nextcloud  only the templates whose id contains this text
  scripts/image-updates.py --all      also show images that are up to date
  scripts/image-updates.py --majors   also list images whose only news is a higher major (databases, caches)
  scripts/image-updates.py -v         under each SECURITY? hit, the matching line of the release notes
  scripts/image-updates.py --digests  also compare, for each pinned image pulled on THIS host, the registry digest of
                                      the same tag with the local one: a rebuild under the same tag shows as REBUILT

How "newer" is decided: the pin is split into prefix + dotted number + suffix (v0.107.0 -> "v", 0.107.0, "";
7.1.5-php8.3-apache -> "", 7.1.5, "-php8.3-apache"). Only tags with the SAME prefix, suffix and number of
components count, so release candidates and other variants are never offered. For each image it shows the newest in
the same major line (a normal template bump) and, separately, the newest of a higher major (a decision, not a
bump). A pin with ONE number (postgres:16-alpine, valkey:9) is a rolling tag: only a higher major is reported.

A tag whose GitHub release is marked pre-release is not offered either (n8n publishes its next minor that way while
its stable tag stays behind); it is named as skipped, and a pin that is itself a pre-release is called out. This needs
a GitHub changelog in the manifest and `gh`.

"SECURITY?" next to an update means a GitHub release note between the pin and the newest tag mentions security,
CVE, GHSA or vulnerability (needs `gh`; best effort, read the notes before trusting it either way). It does NOT
see base-image problems (the mariadb gosu / Go version, PHP inside nextcloud): those stay manual.
"""
import concurrent.futures as cf
import json
import re
import subprocess
import sys
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
UA = "dockwren-image-updates/1"
PIN_RE = re.compile(r"^(?P<pre>(?:[A-Za-z]+-)?[A-Za-z]?)(?P<num>\d+(?:\.\d+)*)(?P<suf>(?:[-_.][A-Za-z0-9._-]*)?)$")
SECURITY_RE = re.compile(
    r"CVE-\d|GHSA-|vulnerab|security (?:fix|update|release|patch|advisor|issue|hardening|bug)|"
    r"(?:fix(?:es|ed)?|patch(?:es|ed)?|address(?:es|ed)?)[^.\n]{0,40}security|\[security\]|^#+\s*security", re.I | re.M)


def vtuple(s):
    return tuple(int(x) for x in s.split("."))


def split_ref(ref):
    """'ghcr.io/o/r:tag' -> (registry host, repo, tag). Docker Hub gets library/ for bare names; lscr.io is ghcr."""
    name, _, tag = ref.rpartition(":") if ":" in ref.rsplit("/", 1)[-1] else (ref, "", "")
    parts = name.split("/")
    if "." in parts[0] or ":" in parts[0]:
        host, repo = parts[0], "/".join(parts[1:])
    else:
        host, repo = "docker.io", name
    if host == "lscr.io":  # linuxserver.io's alias: the same repo path lives on ghcr.io
        host = "ghcr.io"
    if host == "docker.io":
        host = "registry-1.docker.io"
        if "/" not in repo:
            repo = "library/" + repo
    return host, repo, tag


def http(url, headers=None):
    req = urllib.request.Request(url, headers={"User-Agent": UA, **(headers or {})})
    with urllib.request.urlopen(req, timeout=30) as r:
        return r.read(), r.headers


def bearer_token(www_auth, repo):
    kv = dict(re.findall(r'(\w+)="([^"]*)"', www_auth))
    q = {"service": kv.get("service", ""), "scope": f"repository:{repo}:pull"}
    body, _ = http(kv["realm"] + "?" + urllib.parse.urlencode(q))
    j = json.loads(body)
    return j.get("token") or j.get("access_token")


def list_tags(host, repo):
    """All tags of one repo through the registry v2 API (anonymous pull token, follows Link pagination)."""
    url = f"https://{host}/v2/{repo}/tags/list?n=1000"
    headers = {}
    tags = []
    for _ in range(60):
        try:
            body, hdr = http(url, headers)
        except urllib.error.HTTPError as e:
            if e.code == 401 and "Authorization" not in headers:
                headers["Authorization"] = "Bearer " + bearer_token(e.headers.get("WWW-Authenticate", ""), repo)
                continue
            raise
        tags += json.loads(body).get("tags") or []
        m = re.search(r'<([^>]+)>;\s*rel="next"', hdr.get("Link", "") or "")
        if not m:
            return tags
        url = urllib.parse.urljoin(url, m.group(1))
    return tags


MANIFEST_ACCEPT = ", ".join([
    "application/vnd.oci.image.index.v1+json", "application/vnd.docker.distribution.manifest.list.v2+json",
    "application/vnd.oci.image.manifest.v1+json", "application/vnd.docker.distribution.manifest.v2+json"])


def registry_digest(host, repo, tag):
    """Digest the registry serves for repo:tag right now (the index digest, the one `docker pull` records in RepoDigests)."""
    url = f"https://{host}/v2/{repo}/manifests/{tag}"
    headers = {"Accept": MANIFEST_ACCEPT}
    for _ in range(2):
        req = urllib.request.Request(url, method="HEAD", headers={"User-Agent": UA, **headers})
        try:
            with urllib.request.urlopen(req, timeout=30) as r:
                return r.headers["Docker-Content-Digest"]
        except urllib.error.HTTPError as e:
            if e.code == 401 and "Authorization" not in headers:
                headers["Authorization"] = "Bearer " + bearer_token(e.headers.get("WWW-Authenticate", ""), repo)
                continue
            raise
    raise RuntimeError("registry kept answering 401")


def local_digests(ref):
    """Digests this host recorded when it pulled ref, or None when the image is not here."""
    out = subprocess.run(["docker", "image", "inspect", ref, "--format", "{{json .RepoDigests}}"], capture_output=True, text=True)
    if out.returncode != 0:
        return None
    return {d.rpartition("@")[2] for d in json.loads(out.stdout) or []}


def digest_report(refs):
    """Lines for pinned images pulled here whose tag now points at another digest (a rebuild under the same tag)."""
    def one(ref):
        local = local_digests(ref)
        if local is None:
            return ref, None, "not pulled on this host"
        if not local:
            return ref, None, "pulled without a registry digest (built or loaded locally)"
        host, repo, tag = split_ref(ref)
        try:
            return ref, (registry_digest(host, repo, tag), local), None
        except Exception as e:
            return ref, None, f"{type(e).__name__}: {e}"

    with cf.ThreadPoolExecutor(max_workers=8) as ex:
        results = list(ex.map(one, refs))
    rebuilt = [f"{ref}  registry {new[:19]}...  here {sorted(local)[0][:19]}..." for ref, (new, local), _ in
               ((r, v, e) for r, v, e in results if v) if new not in local]
    same = sum(1 for _, v, _ in results if v and v[0] in v[1])
    skipped = [(r, e) for r, v, e in results if not v]
    return rebuilt, same, skipped


def prerelease_versions(rel):
    """Versions that GitHub lists only as pre-release; a tag name with a suffix (v2.0.0-rc.1) says nothing about 2.0.0."""
    pre, stable = set(), set()
    for r in rel or []:
        m = re.search(r"\d+(?:\.\d+)+$", r.get("tag_name", ""))
        if m:
            (pre if r.get("prerelease") else stable).add(vtuple(m[0]))
    return pre - stable


def candidates(tags, pin, skip=frozenset()):
    m = PIN_RE.match(pin)
    if not m:
        return None
    pre, num, suf = m["pre"], m["num"], m["suf"]
    n = num.count(".") + 1
    best_same, best_major = None, None
    cur = vtuple(num)
    for t in tags:
        c = PIN_RE.match(t)
        if not c or c["pre"] != pre or c["suf"] != suf or c["num"].count(".") + 1 != n:
            continue
        v = vtuple(c["num"])
        if v <= cur or v in skip:
            continue
        if v[0] == cur[0]:
            if n > 1 and (best_same is None or v > best_same[0]):
                best_same = (v, t)
        elif best_major is None or v > best_major[0]:
            best_major = (v, t)
    return best_same, best_major, n == 1


def gh_releases(changelog):
    """Release list of the GitHub project a manifest's changelog points to, or None (not GitHub / gh missing / failed)."""
    m = re.match(r"https://github\.com/([^/]+/[^/]+)/releases", changelog or "")
    if not m:
        return None
    try:
        out = subprocess.run(["gh", "api", f"repos/{m[1]}/releases?per_page=100"], capture_output=True, text=True, timeout=40)
        rel = json.loads(out.stdout)
        return rel if isinstance(rel, list) else None
    except Exception:
        return None


def security_notes(rel, cur_ver, new_ver):
    """Releases in (cur_ver, new_ver] whose notes match SECURITY_RE: list of (tag, snippet), or None if notes unknown."""
    if rel is None:
        return None
    hits = []
    for r in rel:
        mv = re.search(r"\d+(?:\.\d+)+", r.get("tag_name", ""))
        if not mv:
            continue
        try:
            v = vtuple(mv[0])
        except ValueError:
            continue
        if cur_ver < v <= new_ver and not r.get("prerelease"):
            hit = SECURITY_RE.search(r.get("body") or "")
            if hit:
                body = r["body"]
                line = body[body.rfind("\n", 0, hit.start()) + 1:].split("\n", 1)[0].strip()
                hits.append((r["tag_name"], line[:110]))
    return hits


def read_templates(only):
    rows = []
    for d in sorted((ROOT / "apps").iterdir()):
        mf, cf_ = d / "manifest.toml", d / "compose.yaml"
        if not (mf.is_file() and cf_.is_file()) or (only and only not in d.name):
            continue
        changelog = next((m[1] for m in [re.search(r'^changelog\s*=\s*"([^"]+)"', mf.read_text(), re.M)] if m), "")
        for line in cf_.read_text().splitlines():
            m = re.match(r"\s*image:\s*['\"]?([^\s'\"#]+)", line)
            if m:
                rows.append((d.name, m[1], changelog))
    return rows


def main():
    args = sys.argv[1:]
    show_all = "--all" in args
    show_majors = "--majors" in args
    show_digests = "--digests" in args
    verbose = "-v" in args
    only = next((a for a in args if not a.startswith("-")), "")
    rows = read_templates(only)
    refs = sorted({r[1] for r in rows if "$" not in r[1]})
    tagcache, errors = {}, {}

    def fetch(ref):
        host, repo, tag = split_ref(ref)
        try:
            return ref, list_tags(host, repo), None
        except Exception as e:  # network, auth, unsupported registry: report it, never hide it
            return ref, None, f"{type(e).__name__}: {e}"

    with cf.ThreadPoolExecutor(max_workers=8) as ex:
        for ref, tags, err in ex.map(fetch, refs):
            tagcache[ref], errors[ref] = tags, err

    gh_urls = sorted({c for _, _, c in rows if c.startswith("https://github.com/")})
    with cf.ThreadPoolExecutor(max_workers=8) as ex:
        gh_cache = dict(zip(gh_urls, ex.map(gh_releases, gh_urls)))

    updates = current = rolling_only = 0
    lines_up, lines_ok, lines_err = [], [], []
    seen = set()
    for app, ref, changelog in rows:
        if (app, ref) in seen:
            continue
        seen.add((app, ref))
        _, _, tag = split_ref(ref)
        if "$" in ref:
            lines_err.append(f"{app:16} {ref}: image uses a variable, not checked")
            continue
        if errors.get(ref):
            lines_err.append(f"{app:16} {ref}: {errors[ref]}")
            continue
        res = candidates(tagcache[ref], tag)
        if res is None:
            lines_err.append(f"{app:16} {ref}: tag shape not understood, check by hand")
            continue
        rel = gh_cache.get(changelog)
        pre = prerelease_versions(rel)
        same, major, rolling = candidates(tagcache[ref], tag, pre)
        held = [r[1] for r, kept in zip(res[:2], (same, major)) if r and r != kept]
        note = f"  (pre-release skipped: {', '.join(held)})" if held else ""
        pinned_pre = vtuple(PIN_RE.match(tag)["num"]) in pre
        if not same and not major and not pinned_pre:
            current += 1
            lines_ok.append(f"{app:16} {ref}  up to date{' (rolling tag)' if rolling else ''}{note}")
            continue
        parts = ["PIN IS A PRE-RELEASE"] if pinned_pre else []
        if same:
            sec = security_notes(rel, vtuple(PIN_RE.match(tag)["num"]), same[0])
            flag = "  SECURITY? " + ",".join(t for t, _ in sec) if sec else ("" if sec is not None else "  (notes and pre-release flag not checked)")
            parts.append(f"-> {same[1]}{flag}")
            updates += 1
        elif major:
            rolling_only += 1
        if major and (show_majors or same):
            parts.append(f"newer major: {major[1]}")
        if parts:
            lines_up.append(f"{app:16} {ref}  " + "  |  ".join(parts) + note)
            if verbose:
                lines_up += [f"{'':16}   {t}: {snip}" for t, snip in (sec or [])] if same else []

    print(f"== newer tags available ({updates} bumps in the same major; {rolling_only} more only have a newer major, --majors lists them)")
    print("\n".join(lines_up) or "(none)")
    if lines_err:
        print(f"\n== could not check ({len(lines_err)})")
        print("\n".join(lines_err))
    if show_all:
        print(f"\n== up to date ({current})")
        print("\n".join(lines_ok))
    else:
        print(f"\n{current} image(s) up to date (--all lists them)")
    if show_digests:
        rebuilt, same, skipped = digest_report(refs)
        print(f"\n== same tag, different digest on the registry ({len(rebuilt)}; {same} pulled image(s) match, "
              f"{len(skipped)} not compared)")
        print("\n".join("REBUILT " + r for r in rebuilt) or "(none)")
        for ref, why in skipped:
            if not why.startswith("not pulled"):
                print(f"could not compare {ref}: {why}")
        print("A REBUILT tag may only carry base-image fixes; `docker pull` it on a test host, not blindly in production.")
    else:
        print("\n--digests also compares tags pulled on this host with the registry (same-tag rebuilds).")
    print("\nNot covered: base-image issues (mariadb gosu / Go, nextcloud PHP).")
    if refs and all(errors[r] for r in refs):
        sys.exit(1)


if __name__ == "__main__":
    main()
