import { test } from 'node:test';
import assert from 'node:assert/strict';

import { createCommentWithTarget, CreateCommentWithTargetInput } from './comment';

const baseUrl = 'https://github.com/owner/repo/blob/reg_actions/20240101_1_reg/';

const input = (
  commentReportFormat: CreateCommentWithTargetInput['commentReportFormat'],
): CreateCommentWithTargetInput =>
  ({
    event: { repository: { full_name: 'owner/repo' } },
    runId: 1,
    sha: 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
    regBranch: 'reg_actions',
    artifactName: 'reg',
    targetRun: { head_sha: 'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb' },
    result: {
      passedItems: ['images/passed.png'],
      failedItems: ['images/changed.png'],
      newItems: ['images/new.png'],
      deletedItems: ['images/deleted.png'],
    },
    date: '20240101',
    customReportPage: null,
    disableBranch: false,
    commentReportFormat,
    artifactId: 2,
  }) as CreateCommentWithTargetInput;

test('table format renders changed, new and deleted items as rows of one table', () => {
  const body = createCommentWithTarget(input('table'));

  assert.ok(
    body.includes(`### 📝 Report

| name | before | after | diff |
|--|--|--|--|
| \`changed.png\` | ![Expected](${baseUrl}expected/changed.png?raw=true) | ![Actual](${baseUrl}actual/changed.png?raw=true) | ![Difference](${baseUrl}diff/changed.webp?raw=true) |
| \`new.png\` |  | ![NewItem](${baseUrl}actual/new.png?raw=true) |  |
| \`deleted.png\` | ![DeleteItem](${baseUrl}expected/deleted.png?raw=true) |  |  |
`),
    body,
  );
  assert.ok(!body.includes('passed.png'));
  assert.ok(!body.includes('<details>'));
});

test('raw and summarized formats keep the collapsed report', () => {
  assert.ok(createCommentWithTarget(input('raw')).includes('<summary>📝 Report</summary>'));
  assert.ok(createCommentWithTarget(input('summarized')).includes('<summary>changed.png</summary>'));
});
