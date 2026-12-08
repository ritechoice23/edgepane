import { Component } from "react";

/** Keeps one crashing app from taking down the whole desktop. */
export default class ErrorBoundary extends Component {
  state = { error: null };

  static getDerivedStateFromError(error) {
    return { error };
  }

  render() {
    if (!this.state.error) return this.props.children;
    return (
      <div className="center">
        <div>
          <h3>This app hit a problem</h3>
          <p className="muted small mono">{String(this.state.error?.message || this.state.error)}</p>
          <button className="btn primary" onClick={() => this.setState({ error: null })}>
            Try again
          </button>
        </div>
      </div>
    );
  }
}
