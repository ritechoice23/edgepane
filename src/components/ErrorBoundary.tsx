import { Component } from "react";
import type { ReactNode } from "react";

export interface ErrorBoundaryProps {
  children?: ReactNode;
}

interface ErrorBoundaryState {
  error: unknown;
}

/** Keeps one crashing app from taking down the whole desktop. */
export default class ErrorBoundary extends Component<ErrorBoundaryProps, ErrorBoundaryState> {
  override state: ErrorBoundaryState = { error: null };

  static getDerivedStateFromError(error: unknown): ErrorBoundaryState {
    return { error };
  }

  override render() {
    if (!this.state.error) return this.props.children;
    return (
      <div className="center">
        <div>
          <h3>This app hit a problem</h3>
          <p className="muted small mono">{String((this.state.error as { message?: unknown } | null)?.message || this.state.error)}</p>
          <button className="btn primary" onClick={() => this.setState({ error: null })}>
            Try again
          </button>
        </div>
      </div>
    );
  }
}
