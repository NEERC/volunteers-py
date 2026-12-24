from unittest.mock import AsyncMock

import pytest

from volunteers.api.v1.attendance.router import get_all_attendance
from volunteers.models import ApplicationForm, Day, Position, User, UserDay
from volunteers.models.attendance import Attendance
from volunteers.services.year import ManagerForYear, YearService


@pytest.mark.parametrize("admin", [True, False])
async def test_only_admin_gets_isu_for_export(admin: bool) -> None:
    service = AsyncMock(spec=YearService)
    service.manager_for_year.return_value = {ManagerForYear(day_id=1, hall_id=None)}
    volunteer = User(id=3, first_name_en="Alex", last_name_en="Smith", isu_id=123456)
    service.get_all_assignments_by_year_id.return_value = [
        UserDay(
            id=day,
            day_id=day,
            day=Day(name=f"Day {day}"),
            application_form=ApplicationForm(user=volunteer),
            position_id=1,
            position=Position(name="Registration"),
            attendance=Attendance.UNKNOWN,
        )
        for day in (1, 2)
    ]

    response = await get_all_attendance(
        year_id=1, user=User(id=2, is_admin=admin), year_service=service
    )

    assert [item.day_id for item in response.attendance] == ([1, 2] if admin else [1])
    assert [item.isu_id for item in response.attendance] == ([123456, 123456] if admin else [None])
