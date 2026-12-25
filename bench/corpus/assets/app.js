(function () {
  var cart = 0;
  document.querySelectorAll('button.add').forEach(function (button) {
    button.addEventListener('click', function () {
      cart += 1;
      var label = document.getElementById('cart');
      if (label) {
        label.textContent = 'Cart: ' + cart + (cart === 1 ? ' item' : ' items');
      }
    });
  });
  var contact = document.getElementById('contact');
  if (contact) {
    contact.addEventListener('submit', function (event) {
      event.preventDefault();
      var name = document.getElementById('name').value || 'nobody';
      document.getElementById('result').textContent = 'Sent by ' + name;
    });
  }
  var find = document.getElementById('find');
  var orders = document.getElementById('orders');
  if (find && orders) {
    find.addEventListener('input', function () {
      var query = find.value.toLowerCase();
      orders.querySelectorAll('tbody tr').forEach(function (row) {
        row.hidden = query !== '' && row.textContent.toLowerCase().indexOf(query) < 0;
      });
    });
  }
  var chart = document.getElementById('chart');
  if (chart && chart.getContext) {
    var points = chart.getAttribute('data-points').split(',').map(Number);
    var context = chart.getContext('2d');
    var step = chart.width / points.length;
    context.fillStyle = '#3b6ea8';
    points.forEach(function (value, index) {
      var height = (value / 100) * (chart.height - 20);
      context.fillRect(index * step + 2, chart.height - height, step - 4, height);
    });
  }
})();
