// How many servers are connected right now, so quitting the whole app can warn first.
let connected = 0;
export const setConnected = (n: number) => { connected = n; };
export const getConnected = () => connected;
