declare module 'virtual:playground' {
  export interface Backend {
    id: string
    description: string
  }
  export interface Language {
    id: string
    description: string
    models: Backend[]
    transports: Backend[]
  }
  /** One generated file, highlighted for both themes. */
  export interface File {
    path: string
    lines: number
    html: string
  }
  export const generator: string
  export const spec: { path: string; html: string }
  export const languages: Language[]
  /** `<lang>.<models>.<transport>` → the files of that target. */
  export const targets: Record<string, () => Promise<{ default: File[] }>>
}
