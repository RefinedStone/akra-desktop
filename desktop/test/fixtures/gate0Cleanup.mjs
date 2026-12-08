// Shared with a deterministic failure-path regression test.
export async function cleanupSteps(steps) {
  const errors = [];
  for (const [name, clean] of steps) {
    try { await clean(); }
    catch (error) { errors.push(name + ": " + String(error)); }
  }
  return errors;
}

export async function bounded(promise, ms, name) {
  let timer;
  try {
    return await Promise.race([promise, new Promise((_, reject) => {
      timer = setTimeout(() => reject(new Error(name + " timed out")), ms);
    })]);
  } finally {
    clearTimeout(timer);
  }
}
