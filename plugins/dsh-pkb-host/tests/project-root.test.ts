import { mkdir, mkdtemp, writeFile } from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import { describe, expect, it } from 'vitest'

import { findProjectRoot } from '../src/project-root.ts'

describe('findProjectRoot', () => {
  it('uses cwd when no ancestor has a .git marker', async () => {
    const cwd = await mkdtemp(path.join(os.tmpdir(), 'pkb-nongit-'))
    expect(findProjectRoot(cwd)).toBe(path.resolve(cwd))
  })

  it('returns the ancestor directory that contains .git', async () => {
    const root = await mkdtemp(path.join(os.tmpdir(), 'pkb-git-'))
    await mkdir(path.join(root, '.git'))
    const nested = path.join(root, 'src', 'pkg')
    await mkdir(nested, { recursive: true })
    expect(findProjectRoot(nested)).toBe(path.resolve(root))
  })

  it('treats a .git file as the project marker (git worktrees)', async () => {
    const root = await mkdtemp(path.join(os.tmpdir(), 'pkb-gitfile-'))
    await writeFile(path.join(root, '.git'), 'gitdir: /tmp/worktrees/v1\n')
    const nested = path.join(root, 'crates')
    await mkdir(nested, { recursive: true })
    expect(findProjectRoot(nested)).toBe(path.resolve(root))
  })
})
