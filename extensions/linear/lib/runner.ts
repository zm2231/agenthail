import type { ProjectResult } from "./sync.ts";

type Waiting = { poll: boolean; promise: Promise<ProjectResult> };

// One run per project at a time. Requests that arrive while one runs share a
// single next run, which polls Linear if any of them asked to.
export class Runner {
  private sync: (project: string, poll: boolean) => Promise<ProjectResult>;
  private running = new Map<string, Promise<unknown>>();
  private waiting = new Map<string, Waiting>();

  constructor(sync: (project: string, poll: boolean) => Promise<ProjectResult>) {
    this.sync = sync;
  }

  // Runs work for the project once no run is under way, holding later runs
  // until it ends.
  exclusive<T>(project: string, work: () => Promise<T>): Promise<T> {
    const before = this.running.get(project) ?? Promise.resolve();
    const result = before.then(work);
    const done = result.then(
      () => {},
      () => {},
    ).then(() => {
      if (this.running.get(project) === done) this.running.delete(project);
    });
    this.running.set(project, done);
    return result;
  }

  run(project: string, poll: boolean): Promise<ProjectResult> {
    const queued = this.waiting.get(project);
    if (queued) {
      queued.poll ||= poll;
      return queued.promise;
    }
    const waiting: Waiting = { poll, promise: null as any };
    const before = this.running.get(project) ?? Promise.resolve();
    waiting.promise = before.then(async () => {
      this.waiting.delete(project);
      try {
        return await this.sync(project, waiting.poll);
      } catch (error: any) {
        return { project, checked: 0, error: error?.message ?? String(error) };
      }
    });
    this.waiting.set(project, waiting);
    const done = waiting.promise.then(() => {
      if (this.running.get(project) === done) this.running.delete(project);
    });
    this.running.set(project, done);
    return waiting.promise;
  }
}
