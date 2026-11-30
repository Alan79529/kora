import { PkbIcon, PkbPage } from './panel.tsx'

interface SlotContext {
  slots: {
    inject: (name: string, register: () => unknown) => void
    register: (meta: Record<string, unknown>, component: unknown) => unknown
  }
}

export const name = 'dsh-pkb'
export const inject = ['slots']

export function apply(ctx: SlotContext): void {
  ctx.slots.inject('sidebar.panellist', () =>
    ctx.slots.register(
      {
        name: 'sidebar.panellist',
        id: 'dsh-pkb',
        order: 70,
        label: () => 'PKB',
      },
      PkbIcon,
    ),
  )
  ctx.slots.inject('main', () =>
    ctx.slots.register(
      {
        name: 'main',
        key: 'dsh-pkb',
      },
      PkbPage,
    ),
  )
}
