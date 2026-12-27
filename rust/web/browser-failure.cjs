const assert = require('node:assert/strict');

// Check the first impression as well as the original reply a player can share.
async function expectFailure(page, title, detail) {
  const box = page.locator('.failure-text', { has: page.getByText(title, { exact: true }) });
  await box.waitFor();
  const reply = box.locator('.detail');
  assert.equal(await box.locator('details[open]').count(), 0);
  assert.equal(await reply.isVisible(), false);
  await box.locator('summary').click();
  await reply.waitFor();
  if (typeof detail === 'string') assert.equal(await reply.innerText(), detail);
  else assert.match(await reply.innerText(), detail);
  await box.locator('summary').click();
  // Chrome can finish closing the disclosure on the next animation frame.
  await reply.waitFor({ state: 'hidden' });
  assert.equal(await box.locator('details[open]').count(), 0);
}

module.exports = { expectFailure };
