// Closes an open menu of a documentation page once it has done its job. Without scripting the menus stay plain folds.
const menus = [...document.querySelectorAll('.doc-tools details')];

document.addEventListener('click', event => {
  for (const menu of menus) {
    if (!menu.contains(event.target) || event.target.closest('a')) menu.open = false;
  }
});

document.addEventListener('keydown', event => {
  if (event.key !== 'Escape') return;
  for (const menu of menus.filter(menu => menu.open)) {
    menu.open = false;
    menu.querySelector('summary').focus();
  }
});
