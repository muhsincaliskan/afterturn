import { defineConfig } from '@playwright/test'

export default defineConfig({
  testDir: 'tests',
  fullyParallel: true,
  timeout: 30_000,
  use: {
    baseURL: 'http://127.0.0.1:8871',
    trace: 'retain-on-failure',
    launchOptions: {
      executablePath: process.env.AFTERTURN_CHROMIUM || undefined,
    },
  },
  webServer: {
    command: 'python3 ../tests/demo.py --port 8871',
    wait: { stdout: /Dashboard fixture ready/ },
    timeout: 150_000,
    gracefulShutdown: { signal: 'SIGTERM', timeout: 15_000 },
    stdout: 'pipe',
  },
})
