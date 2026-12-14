import { Component, type ErrorInfo, type ReactNode } from 'react'

interface Props {
  children: ReactNode
}

/** A render error must not leave the window blank with no way back. */
export class ErrorBoundary extends Component<Props, { error: Error | null }> {
  state: { error: Error | null } = { error: null }

  static getDerivedStateFromError(error: Error): { error: Error } {
    return { error }
  }

  componentDidCatch(error: Error, info: ErrorInfo): void {
    console.error('[render]', error, info.componentStack)
  }

  render(): ReactNode {
    const { error } = this.state
    if (!error) return this.props.children
    return (
      <div className="welcome" role="alert">
        <div style={{ maxWidth: 520, padding: 24, textAlign: 'center' }}>
          <h2>MarkFlow 遇到了问题 / Something went wrong</h2>
          <p style={{ opacity: 0.7, wordBreak: 'break-word' }}>{error.message}</p>
          <button className="btn primary" onClick={() => window.location.reload()}>
            重新加载 / Reload
          </button>
        </div>
      </div>
    )
  }
}
