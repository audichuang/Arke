#!/usr/bin/env node
// Fork: opens an upstream-sync issue on this fork when Koimsurai/Arke publishes a release newer
// than the upstream version of the fork's latest v<version>-fork.<n> release. Adapted from
// audichuang/CodexBar-Mobile's Scripts/upstream-release-monitor.mjs, mention neutralizing included:
// upstream's notes quote people, and an issue here must not notify them.
// Without --apply it only says what it would do.

import process from "node:process";
import { pathToFileURL } from "node:url";

const MAX_MENTION_CLASSIFICATION_RENDERS = 64;
const LABEL = "upstream-sync";

const args = process.argv.slice(2);
const apply = args.includes("--apply");
const dryRun = !apply;
const repo = process.env.GITHUB_REPOSITORY || "audichuang/Arke";
const upstream = "Koimsurai/Arke";
const token = process.env.GITHUB_TOKEN || process.env.GH_TOKEN || "";

const entryPoint = process.argv[1] ? pathToFileURL(process.argv[1]).href : "";
if (import.meta.url === entryPoint) {
  main().catch((error) => {
    console.error(error instanceof Error ? error.message : String(error));
    process.exit(1);
  });
}

async function main() {
  const baseline = latestForkBase(await fetchReleases(repo));
  if (!baseline) {
    throw new Error(`${repo} has no v<version>-fork.<n> release`);
  }
  console.log(`Repository: ${repo}`);
  console.log(`Upstream: ${upstream}`);
  console.log(`Fork is on upstream ${baseline.base} (${baseline.tag})`);

  const newer = (await fetchReleases(upstream))
    .filter((release) => !release.draft && !release.prerelease && parseVersion(release.tag_name))
    .filter((release) => compare(parseVersion(release.tag_name), parseVersion(baseline.base)) > 0)
    .sort((a, b) => compare(parseVersion(a.tag_name), parseVersion(b.tag_name)));
  if (newer.length === 0) {
    console.log("No new upstream releases detected.");
    return;
  }
  console.log(`New releases: ${newer.map((release) => release.tag_name).join(", ")}`);

  const tracked = await fetchTrackedIssues(repo);
  for (const release of newer) {
    const existing = tracked.find((issue) => issue.title.includes(release.tag_name));
    if (existing) {
      console.log(`Issue already exists for ${release.tag_name}: #${existing.number}`);
      continue;
    }
    const title = `上游同步：${upstream} 發布 ${release.tag_name}（fork 目前在 ${baseline.base}）`;
    const body = await buildIssueBody(release, baseline);
    console.log(`${dryRun ? "Would create" : "Creating"} issue: ${title}`);
    if (!dryRun) {
      const created = await request("POST", `/repos/${repo}/issues`, {
        body: { title, body, labels: [LABEL] },
      });
      console.log(`Created #${created.number}: ${created.html_url}`);
    }
  }
}

/** "0.14.0" from "v0.14.0"; null for anything else (rc, fork tags). */
export function parseVersion(tag) {
  const match = /^v(\d+)\.(\d+)\.(\d+)$/.exec(tag);
  return match ? match.slice(1).map(Number) : null;
}

function compare(a, b) {
  for (let i = 0; i < 3; i += 1) {
    if (a[i] !== b[i]) return a[i] - b[i];
  }
  return 0;
}

/** The highest upstream version among the fork's published v<version>-fork.<n> releases. */
export function latestForkBase(releases) {
  let best = null;
  for (const release of releases) {
    const match = /^(v\d+\.\d+\.\d+)-fork\.\d+$/.exec(release.tag_name);
    if (release.draft || !match) continue;
    if (!best || compare(parseVersion(match[1]), parseVersion(best.base)) > 0) {
      best = { base: match[1], tag: release.tag_name };
    }
  }
  return best;
}

async function fetchReleases(fullName) {
  const releases = [];
  for (let page = 1; page <= 5; page += 1) {
    const chunk = await request("GET", `/repos/${fullName}/releases?per_page=100&page=${page}`);
    releases.push(...chunk);
    if (chunk.length < 100) break;
  }
  return releases;
}

async function fetchTrackedIssues(fullName) {
  const issues = [];
  for (let page = 1; page <= 5; page += 1) {
    const chunk = await request(
      "GET",
      `/repos/${fullName}/issues?state=all&labels=${LABEL}&per_page=100&page=${page}`,
    );
    issues.push(...chunk.filter((issue) => !issue.pull_request));
    if (chunk.length < 100) break;
  }
  return issues;
}

async function request(method, path, options = {}) {
  if (!dryRun && !token) {
    throw new Error("GITHUB_TOKEN or GH_TOKEN is required when using --apply");
  }
  const headers = {
    Accept: "application/vnd.github+json",
    "X-GitHub-Api-Version": "2022-11-28",
  };
  if (token) headers.Authorization = `Bearer ${token}`;
  if (options.body) headers["Content-Type"] = "application/json";
  const init = { method, headers };
  if (options.body) init.body = JSON.stringify(options.body);
  const response = await fetch(`https://api.github.com${path}`, init);
  if (!response.ok) {
    const text = await response.text();
    throw new Error(`${method} ${path} failed: ${response.status} ${text.slice(0, 500)}`);
  }
  if (response.status === 204) return null;
  const type = response.headers.get("content-type") || "";
  return type.includes("json") ? response.json() : response.text();
}

async function buildIssueBody(release, baseline) {
  const tag = release.tag_name;
  const date = release.published_at ? release.published_at.slice(0, 10) : "unknown";
  const url = release.html_url || `https://github.com/${upstream}/releases/tag/${tag}`;
  const raw = (release.body || "").trim() || "_上游沒有寫 release notes。_";
  const neutralized = await neutralizeImportedMarkdownMentions(raw, { context: repo });
  if (neutralized.classificationIncomplete) {
    throw new Error(`Release notes of ${tag} exceeded the ${MAX_MENTION_CLASSIFICATION_RENDERS}-render limit`);
  }
  if (
    neutralized.linkDriftDetected ||
    hasRenderedGitHubMentionAnchors(neutralized.rendered) ||
    !haveMatchingNonMentionLinks(neutralized.renderedSource, neutralized.rendered)
  ) {
    throw new Error(`Release notes of ${tag} still mention someone or changed links after neutralizing`);
  }
  return `上游 [${upstream}](https://github.com/${upstream}) 在 ${date} 發布 [${tag}](${url})，比 fork 最新的 ${baseline.tag}（上游 ${baseline.base}）新。

照 FORK.md 把 feat/msg-subject rebase 到 ${tag}，發 ${tag}-fork.1。

---

## ${tag} release notes（上游原文）

${neutralized.markdown}

---
*upstream-monitor workflow 自動開立*
`;
}

async function renderGitHubMarkdown(markdown, context) {
  return request("POST", "/markdown", {
    body: {
      text: markdown,
      mode: "gfm",
      context,
    },
  });
}

export async function neutralizeImportedMarkdownMentions(
  markdown,
  { context = repo, renderMarkdown = renderGitHubMarkdown } = {},
) {
  const renderedSource = await renderMarkdown(markdown, context);
  const sourceMentionCount = renderedGitHubMentionAnchorCount(renderedSource);
  const acceptedCandidates = [];
  let linkDriftDetected = false;
  let classificationIncomplete = false;
  let renderCount = 1;

  if (sourceMentionCount > 0) {
    const classifyCandidates = async (candidates) => {
      if (candidates.length === 0 || classificationIncomplete) {
        return;
      }
      if (renderCount >= MAX_MENTION_CLASSIFICATION_RENDERS - 1) {
        classificationIncomplete = true;
        return;
      }

      const trialMarkdown = insertWordJoinerCandidates(markdown, candidates);
      const renderedTrial = await renderMarkdown(trialMarkdown, context);
      renderCount += 1;
      const removedMentionCount = sourceMentionCount - renderedGitHubMentionAnchorCount(renderedTrial);
      if (removedMentionCount <= 0) {
        return;
      }
      const linksMatch = haveMatchingNonMentionLinks(renderedSource, renderedTrial);
      if (linksMatch && removedMentionCount === candidates.length) {
        acceptedCandidates.push(...candidates);
        return;
      }
      if (candidates.length === 1) {
        if (linksMatch) {
          acceptedCandidates.push(candidates[0]);
        } else {
          linkDriftDetected = true;
        }
        return;
      }

      const midpoint = Math.floor(candidates.length / 2);
      await classifyCandidates(candidates.slice(0, midpoint));
      await classifyCandidates(candidates.slice(midpoint));
    };

    await classifyCandidates(findPotentialMentionCandidates(markdown));
  }

  if (classificationIncomplete) {
    return {
      markdown,
      renderedSource,
      rendered: renderedSource,
      linkDriftDetected,
      classificationIncomplete,
      renderCount,
    };
  }

  const neutralizedMarkdown = insertWordJoinerCandidates(markdown, acceptedCandidates);
  const rendered =
    acceptedCandidates.length === 0 ? renderedSource : await renderMarkdown(neutralizedMarkdown, context);
  if (acceptedCandidates.length > 0) {
    renderCount += 1;
  }

  return {
    markdown: neutralizedMarkdown,
    renderedSource,
    rendered,
    linkDriftDetected,
    classificationIncomplete,
    renderCount,
  };
}

function findPotentialMentionCandidates(markdown) {
  const handle = String.raw`[A-Za-z0-9](?:[A-Za-z0-9-]{0,38})`;
  const suffix = String.raw`(?=${handle}(?:/${handle})?(?![A-Za-z0-9-]))`;
  const boundary = String.raw`(^|[^\p{L}\p{N}_])`;
  const candidate = new RegExp(`${boundary}(@|&#0*64;|&#x0*40;|&commat;)${suffix}`, "giu");

  return [...markdown.matchAll(candidate)].map((match) => ({
    insertionIndex: match.index + match[1].length + match[2].length,
  }));
}

function insertWordJoinerCandidates(markdown, candidates) {
  let output = markdown;
  for (const candidate of [...candidates].sort((left, right) => right.insertionIndex - left.insertionIndex)) {
    output = `${output.slice(0, candidate.insertionIndex)}\u2060${output.slice(candidate.insertionIndex)}`;
  }
  return output;
}

function hasRenderedGitHubMentionAnchors(html) {
  return renderedGitHubMentionAnchorCount(html) > 0;
}

function renderedGitHubMentionAnchorCount(html) {
  const anchor = /<a\b([^>]*)>[\s\S]*?<\/a>/gi;
  return [...html.matchAll(anchor)].filter((match) => hasGitHubMentionClass(match[1])).length;
}

function haveMatchingNonMentionLinks(before, after) {
  return JSON.stringify(nonMentionLinkTargets(before)) === JSON.stringify(nonMentionLinkTargets(after));
}

function nonMentionLinkTargets(html) {
  const targets = [];
  const anchorStart = /<a\b([^>]*)>/gi;

  for (const match of html.matchAll(anchorStart)) {
    if (hasGitHubMentionClass(match[1])) {
      continue;
    }
    const href = /\bhref=(["'])(.*?)\1/i.exec(match[1]);
    if (href) {
      targets.push(href[2]);
    }
  }

  return targets;
}

function hasGitHubMentionClass(attributes) {
  const classAttribute = /\bclass=(["'])(.*?)\1/i.exec(attributes);
  const classes = classAttribute?.[2].split(/\s+/) || [];
  return classes.includes("user-mention") || classes.includes("team-mention");
}

