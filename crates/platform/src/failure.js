const retry = document.getElementById('retry');
retry.addEventListener('click', () => {
  const address = retry.dataset.address;
  if (location.href === address) location.reload();
  else location.replace(address);
});
retry.focus();
